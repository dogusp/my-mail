//! `Messages`: the QML singleton list model of the open message list (ARCHITECTURE §9.3). What it
//! shows, reads and asks is worked out in `messages_view.rs`; this object keeps the rows Qt sees
//! and replays each edit on them between Qt's begin and end calls, so a list of 100 000 messages
//! opens, grows and changes in a few ranges.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{
    QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant, QVector,
};
use my_mail_core::commands::CommandId;
use my_mail_core::{
    ActionCommand, Command, Event, ListScope, MailCommand, MessageId, SettingChange, Timestamp,
};

use super::acting::{self, Choice, OpenList, RowMarks};
use super::actions_text::act;
use super::commands::{act_on, perform};
use super::commands_view::{Does, does};
use super::compose::run;
use super::hub;
use super::list_rows::{Edit, Row as _, Rows, Signal};
use super::message_text::{HERE, Shown};
use super::messages_view::{Effect, Face, Item, MessagesView, RowDraft};
use super::reading_view::Selection;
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
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(QString, account, READ, NOTIFY)]
        #[qproperty(QString, state, READ, NOTIFY)]
        #[qproperty(QString, empty_kind, READ, NOTIFY)]
        #[qproperty(QString, empty_title, READ, NOTIFY)]
        #[qproperty(QString, empty_note, READ, NOTIFY)]
        #[qproperty(QString, empty_action, READ, NOTIFY)]
        #[qproperty(i32, current_row, READ, NOTIFY)]
        #[qproperty(QString, focus, READ, NOTIFY)]
        #[qproperty(QString, other_label, READ, NOTIFY)]
        #[qproperty(QString, filter, READ, NOTIFY)]
        #[qproperty(QString, sort, READ, NOTIFY)]
        #[qproperty(QString, people_text, READ, NOTIFY)]
        #[qproperty(bool, reversed, READ, NOTIFY)]
        #[qproperty(bool, conversations, READ, NOTIFY)]
        #[qproperty(QString, order_text, READ, NOTIFY)]
        #[qproperty(QString, reversed_text, READ, NOTIFY)]
        #[qproperty(bool, can_group, READ, NOTIFY)]
        #[qproperty(QString, sign_in_text, READ, NOTIFY)]
        #[qproperty(QString, sign_in_account, READ, NOTIFY)]
        #[qproperty(QString, servers_account, READ, NOTIFY)]
        type Messages = super::MessagesRust;

        /// The rows on screen.
        #[qinvokable]
        fn show_rows(self: Pin<&mut Messages>, first: i32, last: i32);

        /// Selects a row.
        #[qinvokable]
        fn select_row(self: Pin<&mut Messages>, row: i32);

        /// A row was clicked: it is selected, and a draft that only this computer has opens in the writing
        /// window, for there is nothing of it to read.
        #[qinvokable]
        fn click_row(self: Pin<&mut Messages>, row: i32);

        /// Goes on writing the draft of a row; false when it is none.
        #[qinvokable]
        fn open_draft(self: &Messages, row: i32) -> bool;

        /// Opens or closes a conversation.
        #[qinvokable]
        fn set_expanded(self: Pin<&mut Messages>, row: i32, expanded: bool);

        /// Shows the rest of the conversation whose last shown message `row` is (`moreText`).
        #[qinvokable]
        fn show_more(self: Pin<&mut Messages>, row: i32);

        /// The row of the conversation `row` is in.
        #[qinvokable]
        fn conversation_row(self: &Messages, row: i32) -> i32;

        /// `all`, `unread`, `flagged`, `to-me` or `has-files`.
        #[qinvokable]
        fn set_filter(self: Pin<&mut Messages>, name: &QString);

        /// `focused` or `other`.
        #[qinvokable]
        fn set_focus(self: Pin<&mut Messages>, name: &QString);

        /// `date`, `from` or `subject`.
        #[qinvokable]
        fn sort_by(self: Pin<&mut Messages>, name: &QString);

        /// Turns the order around.
        #[qinvokable]
        fn set_reversed(self: Pin<&mut Messages>, reversed: bool);

        /// One row for each conversation, or for each message.
        #[qinvokable]
        fn set_conversations(self: Pin<&mut Messages>, on: bool);

        /// What the empty list offers.
        #[qinvokable]
        fn run_empty_action(self: Pin<&mut Messages>);

        /// Bring `row` on screen; -1: another list, from its top.
        #[qsignal]
        fn reveal_requested(self: Pin<&mut Messages>, row: i32);

        /// Words for screen readers.
        #[qsignal]
        fn announcement(self: Pin<&mut Messages>, text: QString);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut Messages>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut Messages>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut Messages>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut Messages>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut Messages>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &Messages, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &Messages, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &Messages) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &Messages, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for Messages {}
    impl cxx_qt::Initialize for Messages {}
}

/// The roles, from `Qt::UserRole` (256) on, with their QML names.
const ROLES: [&str; 29] = [
    "loaded",
    "section",
    "sectionStart",
    "child",
    "unread",
    "selected",
    "sender",
    "initials",
    "time",
    "subject",
    "preview",
    "draft",
    "conversationCount",
    "expanded",
    "importance",
    "invitation",
    "attachments",
    "flagged",
    "spokenName",
    "checked",
    "category",
    "categoryColour",
    "categoryOthers",
    "dueText",
    "overdue",
    "moreText",
    "hereText",
    "locked",
    "sealed",
];
const FIRST_ROLE: i32 = 256;

/// The Rust side of `Messages`.
pub struct MessagesRust {
    title: QString,
    account: QString,
    state: QString,
    empty_kind: QString,
    empty_title: QString,
    empty_note: QString,
    empty_action: QString,
    current_row: i32,
    focus: QString,
    other_label: QString,
    filter: QString,
    sort: QString,
    people_text: QString,
    reversed: bool,
    conversations: bool,
    order_text: QString,
    reversed_text: QString,
    can_group: bool,
    sign_in_text: QString,
    sign_in_account: QString,
    servers_account: QString,
    /// The rows as Qt knows them.
    rows: Rows<Item>,
    face: Face,
    /// What `Reading` was told is selected.
    selection: Selection,
    told: Told,
    /// How often the list had changed when the core was asked about the selection.
    asked_at: u64,
    view: MessagesView,
}

/// What the commands were told last.
#[derive(Default)]
struct Told {
    list: OpenList,
    choice: Choice,
    marks: (usize, Vec<RowMarks>),
}

impl Default for MessagesRust {
    fn default() -> Self {
        let view = MessagesView::new(hub::settings().conversations);
        let face = view.face();
        Self {
            title: QString::from(&face.title),
            account: QString::from(&face.account),
            state: QString::from(face.state),
            empty_kind: QString::from(face.empty_kind),
            empty_title: QString::from(&face.empty_title),
            empty_note: QString::from(face.empty_note),
            empty_action: QString::from(&face.empty_action),
            current_row: -1,
            focus: QString::from(face.focus),
            other_label: QString::from(&face.other_label),
            filter: QString::from(face.filter),
            sort: QString::from(face.sort),
            people_text: QString::from(face.people_text),
            reversed: face.reversed,
            conversations: face.conversations,
            order_text: QString::from(face.order_text),
            reversed_text: QString::from(face.reversed_text),
            can_group: face.can_group,
            sign_in_text: QString::from(&face.sign_in_text),
            sign_in_account: QString::from(&face.sign_in_account),
            servers_account: QString::from(&face.servers_account),
            rows: Rows::default(),
            face,
            selection: Selection::default(),
            told: Told::default(),
            asked_at: 0,
            view,
        }
    }
}

impl cxx_qt::Initialize for qobject::Messages {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_messages(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("Messages created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(event, Event::Accounts(_) | Event::Mail(_)) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            let shown = thread.queue(move |messages| {
                messages.with(|view, calendar| view.apply(&event, calendar));
            });
            match shown {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::QueryAccounts);
        send(Command::Mail(MailCommand::Query));
        if let Some(scope) = hub::opened_list() {
            self.open(scope);
        }
    }
}

/// The colour of the category a row shows; the account's list has it.
fn category_colour(row: &Item) -> &'static str {
    let Some(category) = row.message().categories.first() else {
        return "";
    };
    acting::with(|acting| {
        let known = acting.categories(row.message().account);
        let key = category.key();
        let one = known.iter().find(|one| one.name.key() == key);
        one.map_or("", |one| my_mail_core::category_colour_id(one.colour))
    })
}

fn qt_index(index: usize) -> i32 {
    i32::try_from(index).unwrap_or(i32::MAX)
}

/// The places `first..first + count` as Qt names a range.
fn range(first: usize, count: usize) -> (i32, i32) {
    (qt_index(first), qt_index(first + count - 1))
}

impl qobject::Messages {
    /// Lets the view logic do something, then shows what came of it.
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut MessagesView, &Calendar)) {
        let calendar = Calendar::system(Timestamp::now());
        call(&mut self.as_mut().rust_mut().view, &calendar);
        self.show();
    }

    /// Shows what the view logic has now: the rows, the selection, the properties, and last what
    /// it asks for, so that whoever hears of it sees everything in place.
    fn show(mut self: Pin<&mut Self>) {
        let before = (self.rows.len(), self.rows.before(), self.rows.held().len());
        let edits = self.as_mut().rust_mut().view.take_edits();
        let mut moved = false;
        for edit in &edits {
            moved |= self.as_mut().replay(edit);
        }
        debug_assert!(self.view.same_rows(&self.rows), "Qt sees the view's rows");
        self.as_mut().show_current(moved);
        let another = self.as_mut().show_face();
        let after = (self.rows.len(), self.rows.before(), self.rows.held().len());
        if another || before.0 != after.0 {
            tracing::debug!(
                state = self.face.state,
                rows = after.0,
                filter = self.face.filter,
                focus = self.face.focus,
                "list shown"
            );
        }
        if before != after {
            tracing::debug!(first = after.1, count = after.2, "list rows held");
        }
        let selection = self.view.reading();
        if selection != self.selection {
            self.as_mut().rust_mut().selection.clone_from(&selection);
            hub::select(selection);
        }
        self.as_mut().show_choice();
        let effects = self.as_mut().rust_mut().view.take_effects();
        for effect in effects {
            match effect {
                Effect::Send(command) => send(Command::Mail(command)),
                Effect::KeepConversations(on) => {
                    hub::change_setting(SettingChange::Conversations(on));
                }
                Effect::Reveal(row) => {
                    let row = row.map_or(-1, qt_index);
                    self.as_mut().reveal_requested(row);
                }
                Effect::Announce(text) => {
                    self.as_mut().announcement(QString::from(&text));
                }
                Effect::Closed(scope) => {
                    hub::folders(move |folders| folders.list_closed(scope));
                }
            }
        }
    }

    /// What is selected, for the commands: at once, so that the next key means what is shown.
    fn show_choice(mut self: Pin<&mut Self>) {
        let list = self.view.open_list();
        let choice = self.view.choice();
        let marks = self.view.row_marks();
        let changes = self.view.changes();
        let told = &self.told;
        // Asked about again when the list changed: some may have come or gone.
        let again = choice.selection.is_some() && self.asked_at != changes;
        if !again && told.marks == marks && told.list == list && told.choice == choice {
            return;
        }
        let another = told.choice.selection != choice.selection;
        let boxes = told.choice.selecting != choice.selecting
            || told.choice.everything != choice.everything
            || (choice.selecting && another);
        let request = acting::with(|acting| {
            acting.list = list;
            acting.rows.clone_from(&marks);
            acting.choose(choice.clone())
        });
        if let Some(selection) = choice.selection.clone().filter(|_| another || again) {
            let describe = ActionCommand::DescribeSelection { request, selection };
            send(act(describe));
            self.as_mut().rust_mut().asked_at = changes;
        }
        self.as_mut().rust_mut().told = Told {
            list,
            choice,
            marks,
        };
        let count = self.rows.held().len();
        if boxes && count > 0 {
            let (top, bottom) = range(self.rows.before(), count);
            self.changed(top, bottom);
        }
        hub::acting_changed();
    }

    /// Shows the boxes, or puts them away with what they hold.
    pub(crate) fn set_selecting(self: Pin<&mut Self>, on: bool) {
        self.with(|view, _| view.set_selecting(on));
    }

    pub(crate) fn toggle(self: Pin<&mut Self>, row: i32) {
        if let Ok(row) = usize::try_from(row) {
            self.with(|view, _| view.toggle(row));
        }
    }

    pub(crate) fn extend_to(self: Pin<&mut Self>, row: i32) {
        if let Ok(row) = usize::try_from(row) {
            self.with(|view, _| view.extend_to(row));
        }
    }

    pub(crate) fn select_all(self: Pin<&mut Self>) {
        self.with(|view, _| view.select_all());
    }

    /// The user took what is selected out of the list.
    pub(crate) fn taken_out(self: Pin<&mut Self>) {
        let after = hub::settings().after_removing;
        self.with(|view, _| view.taken_out(after));
    }

    /// A quick action: to this row, whatever is selected.
    pub(crate) fn run_on_row(self: Pin<&mut Self>, id: CommandId, row: i32) {
        let Some((row, choice)) = usize::try_from(row)
            .ok()
            .and_then(|row| Some((row, self.view.choice_of(row)?)))
        else {
            return;
        };
        // The one that is shown: as its key does it.
        if self.view.current() == Some(row) && !self.told.choice.selecting {
            perform(id, None);
            return;
        }
        let does = acting::with(|acting| acting.about(&choice, |acting| does(id, None, acting)));
        if let Some(Does::Act(action)) = does {
            tracing::debug!(command = id.id(), "command");
            act_on(Some(choice), action);
        }
    }

    /// Shows a message from outside the list.
    pub(crate) fn open_message(self: Pin<&mut Self>, message: MessageId) {
        self.with(|view, _| view.open_message(message));
    }

    /// Plays one edit on the model, with Qt's notifications around it; whether rows came or went.
    fn replay(mut self: Pin<&mut Self>, edit: &Edit<Item>) -> bool {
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
                    true
                }
                Signal::Removed { first, count } => {
                    let (first, last) = range(first, count);
                    self.as_mut().begin_remove_rows(&root, first, last);
                    self.as_mut().rust_mut().rows.apply(edit);
                    self.end_remove_rows();
                    true
                }
                Signal::Changed { first, count } => {
                    let (first, last) = range(first, count);
                    self.as_mut().rust_mut().rows.apply(edit);
                    self.changed(first, last);
                    false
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

    /// Shows which row is selected; `moved` when rows came or went, so that the same number may be
    /// another message's.
    fn show_current(mut self: Pin<&mut Self>, moved: bool) {
        let next = self.view.current().map_or(-1, qt_index);
        let before = self.current_row;
        if next == before && !moved {
            return;
        }
        self.as_mut().rust_mut().current_row = next;
        // The held rows are told again: which of them drew the selection depends on how rows were
        // inserted and removed since.
        let first = self.rows.before();
        let count = self.rows.held().len();
        if count > 0 {
            let (first, last) = range(first, count);
            self.as_mut().changed(first, last);
        }
        if next == before {
            return;
        }
        tracing::debug!(row = next, "message selected");
        self.current_row_changed();
    }

    /// Copies the view's words into the properties and notifies those that changed; false when none
    /// did.
    fn show_face(mut self: Pin<&mut Self>) -> bool {
        let next = self.view.face();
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
        macro_rules! flag {
            ($field:ident, $notify:ident) => {
                if before.$field != next.$field {
                    self.as_mut().rust_mut().$field = next.$field;
                    self.as_mut().$notify();
                }
            };
        }
        text!(title, title_changed);
        text!(account, account_changed);
        text!(empty_kind, empty_kind_changed);
        text!(empty_title, empty_title_changed);
        text!(empty_note, empty_note_changed);
        text!(empty_action, empty_action_changed);
        text!(focus, focus_changed);
        text!(other_label, other_label_changed);
        text!(filter, filter_changed);
        text!(sort, sort_changed);
        text!(people_text, people_text_changed);
        flag!(reversed, reversed_changed);
        flag!(conversations, conversations_changed);
        text!(order_text, order_text_changed);
        text!(reversed_text, reversed_text_changed);
        flag!(can_group, can_group_changed);
        text!(sign_in_text, sign_in_text_changed);
        text!(sign_in_account, sign_in_account_changed);
        text!(servers_account, servers_account_changed);
        // The state last, so that what a view shows for it is there already.
        text!(state, state_changed);
        // While another list is on its way, the counts of the one before stay.
        let words = |face: &Face| {
            let face = face.clone();
            [face.folder_text, face.brief_text, face.position_text]
        };
        let now = words(&next);
        if words(&before) != now && !next.folder_text.is_empty() {
            hub::status(move |status| status.show_folder(now));
        }
        if before.folder_text != next.folder_text && !next.folder_text.is_empty() {
            let counts = next.counts.clone();
            hub::reading(move |reading| reading.show_folder(counts));
        }
        true
    }

    /// The folder pane opened a list.
    pub(crate) fn open(self: Pin<&mut Self>, scope: ListScope) {
        self.with(|view, _| view.open(scope));
    }

    /// Focused to Other and back.
    pub(crate) fn switch_tab(self: Pin<&mut Self>) {
        self.with(|view, _| view.switch_tab());
    }

    /// The next message, or the one before.
    pub(crate) fn step(self: Pin<&mut Self>, step: isize) {
        self.with(|view, _| view.step(step));
    }

    /// A minute went by.
    pub(crate) fn minute(self: Pin<&mut Self>) {
        self.with(MessagesView::tick);
    }

    /// The settings changed.
    pub(crate) fn refresh_settings(self: Pin<&mut Self>) {
        let on = hub::settings().conversations;
        self.with(|view, _| view.conversations_chosen(on));
    }

    fn show_rows(self: Pin<&mut Self>, first: i32, last: i32) {
        if let (Ok(first), Ok(last)) = (usize::try_from(first), usize::try_from(last)) {
            self.with(|view, calendar| view.show_rows(first, last, calendar));
        }
    }

    fn select_row(self: Pin<&mut Self>, row: i32) {
        if let Ok(row) = usize::try_from(row) {
            self.with(|view, _| view.select(row));
        }
    }

    fn open_draft(&self, row: i32) -> bool {
        let row = usize::try_from(row).ok();
        let Some(draft) = row.and_then(|row| self.view.draft_at(row)) else {
            return false;
        };
        run(|desk| match draft {
            RowDraft::Message(message) => desk.go_on(message),
            RowDraft::Here(draft) => desk.go_on_here(draft),
        });
        true
    }

    fn click_row(mut self: Pin<&mut Self>, row: i32) {
        self.as_mut().select_row(row);
        let at = usize::try_from(row).ok();
        if let Some(draft) = at.and_then(|row| self.view.draft_here_at(row)) {
            run(|desk| desk.go_on_here(draft));
        } else {
            hub::open_in_place();
        }
    }

    fn set_expanded(self: Pin<&mut Self>, row: i32, expanded: bool) {
        if let Ok(row) = usize::try_from(row) {
            self.with(|view, calendar| view.set_expanded(row, expanded, calendar));
        }
    }

    fn show_more(self: Pin<&mut Self>, row: i32) {
        if let Ok(row) = usize::try_from(row) {
            self.with(|view, calendar| view.unfold(row, calendar));
        }
    }

    fn conversation_row(&self, row: i32) -> i32 {
        usize::try_from(row).map_or(-1, |row| qt_index(self.view.conversation_row(row)))
    }

    fn set_filter(self: Pin<&mut Self>, name: &QString) {
        let name = name.to_string();
        self.with(|view, _| view.set_filter(&name));
    }

    fn set_focus(self: Pin<&mut Self>, name: &QString) {
        let name = name.to_string();
        self.with(|view, _| view.set_focus(&name));
    }

    fn sort_by(self: Pin<&mut Self>, name: &QString) {
        let name = name.to_string();
        self.with(|view, _| view.sort_by(&name));
    }

    fn set_reversed(self: Pin<&mut Self>, reversed: bool) {
        self.with(|view, _| view.set_reversed(reversed));
    }

    fn set_conversations(self: Pin<&mut Self>, on: bool) {
        self.with(|view, _| view.set_conversations(on));
    }

    fn run_empty_action(self: Pin<&mut Self>) {
        self.with(|view, _| view.run_empty_action());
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
        match role - FIRST_ROLE {
            0 => QVariant::from(&row.is_some()),
            1 => text(row.map_or("", |row| &row.section)),
            2 => QVariant::from(&row.is_some_and(|row| row.section_start)),
            3 => QVariant::from(&row.is_some_and(Item::child)),
            4 => QVariant::from(&shown.unread),
            5 => QVariant::from(&(index.row() == self.current_row)),
            6 => text(&shown.sender),
            7 => text(&shown.initials),
            8 => text(&shown.time),
            9 => text(&shown.subject),
            10 => text(&shown.preview),
            11 => QVariant::from(&shown.draft),
            12 => QVariant::from(&i32::try_from(shown.count).unwrap_or(i32::MAX)),
            13 => QVariant::from(&self.rows.open(at)),
            14 => QVariant::from(&shown.importance),
            15 => QVariant::from(&shown.invitation),
            16 => QVariant::from(&shown.attachments),
            17 => QVariant::from(&shown.flagged),
            18 => text(&shown.spoken_name),
            19 => QVariant::from(&self.view.chosen(at)),
            20 => text(&shown.category),
            21 => text(row.map_or("", category_colour)),
            22 => QVariant::from(&shown.category_others),
            23 if self.view.shows_flagged() => text(&shown.due),
            23 => text(""),
            24 => QVariant::from(&shown.overdue),
            25 => match row.map_or(0, |row| row.more) {
                0 => text(""),
                more => text(&format!("Show {more} more")),
            },
            26 => text(if shown.here { HERE } else { "" }),
            27 => QVariant::from(&shown.locked),
            28 => QVariant::from(&shown.sealed),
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
