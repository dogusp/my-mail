//! What the `Messages` model shows: the open list as a window onto the core's (ARCHITECTURE §9.3,
//! §9.4). Plain Rust, tested without Qt against a small core of its own.
//!
//! **What is read.** The view says which rows are on screen; the rows around them are asked for
//! ([`READ_AHEAD`]), those far away are let go ([`KEPT`]). Scrolling on reads from the row at the
//! end of what is held, a jump from an offset. One window is asked for at a time, and only the
//! answer to the last request counts: an answer for another list, or one that a change has
//! overtaken, is dropped.
//!
//! **What changes.** When the core says the list changed, what is held is read again with some
//! room around it, and the two readings are compared ([`Planned::refresh`]): rows that came or
//! went are inserted or removed where they are, everything else stays in its place. How far the
//! rows can have moved is at most the number of messages that changed.
//!
//! **Expanded conversations** are read whole, and again when something in them may have changed.
//! One that is scrolled far away is only remembered, and opens again when it comes back.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use my_mail_core::writing::DraftId;
use my_mail_core::{
    AccountId, AfterRemoving, Classification, ConversationAnswer, ConversationKey, ConversationRow,
    Event, FolderId, FolderRole, Grouping, ListChange, ListClosed, ListFilter, ListId, ListRow,
    ListScope, ListState, ListUpdate, ListView, MAX_AHEAD, MAX_WINDOW, MailCommand, MailEvent,
    MessageId, MessageSummary, ReadingTarget, RowKey, Selection, SelectionFacts, SortBy,
    WindowAnswer, WindowStart,
};

use super::acting::{Choice, OpenList, RowMarks};
use super::chosen::Chosen;
use super::list_rows::{Edit, End, Planned, Row, Rows};
use super::mail_data::MailData;
use super::message_text::{self, Shown};
use super::reading_view;
use super::when::Calendar;

/// How many rows are read when a list opens: more than any screen shows.
const FIRST: usize = 100;

/// How many rows beyond the screen are held at least, on each side.
const READ_AHEAD: usize = 60;

/// How many rows beyond the screen are kept once they are read.
const KEPT: usize = 200;

/// The largest step to a place that is still read on to from what is held; further is a jump.
const STEP: usize = 400;

/// The most room read around what is held when the list changed: enough to find the rows again
/// after that many came or went above them.
const ROOM: usize = 300;

/// A conversation of at least so many messages opens with the first few of them, so that the rest of
/// the folder is not pushed out of reach (DESIGN §3.25).
const LONG: usize = 10;
const FIRST_SHOWN: usize = 5;

/// What a top row stands for: it stays the same however its messages come and go.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum RowId {
    Conversation(ConversationKey),
    Message(MessageId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    Top(Box<ListRow>),
    Under(Box<ConversationRow>),
}

/// A row of the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    id: RowId,
    source: Source,
    pub(crate) shown: Shown,
    /// "Today"; empty in a list that is not by date.
    pub(crate) section: String,
    /// It is the first of its section.
    pub(crate) section_start: bool,
    /// How many messages of the conversation come after it that are not shown (DESIGN §3.25).
    pub(crate) more: usize,
}

impl Row for Item {
    type Id = RowId;

    fn id(&self) -> &RowId {
        &self.id
    }

    fn child(&self) -> bool {
        matches!(self.source, Source::Under(_))
    }
}

impl Item {
    pub(super) fn message(&self) -> &my_mail_core::MessageSummary {
        match &self.source {
            Source::Top(row) => &row.message,
            Source::Under(row) => &row.message,
        }
    }

    /// The draft it is, when only this computer has that and nothing else is in the row: it is never read,
    /// only written on.
    fn only_here(&self) -> Option<DraftId> {
        self.message()
            .draft_here()
            .filter(|_| self.child() || self.shown.count <= 1)
    }

    pub(super) fn key(&self) -> &RowKey {
        match &self.source {
            Source::Top(row) => &row.key,
            Source::Under(row) => &row.key,
        }
    }
}

/// A draft in the list, as it is opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowDraft {
    /// The server has it.
    Message(MessageId),
    /// Only this computer does.
    Here(DraftId),
}

/// What the object does after a call, besides replaying the edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(MailCommand),
    /// Keep the user's choice about conversations.
    KeepConversations(bool),
    /// Bring a row on screen; `None` is the top of a new list.
    Reveal(Option<usize>),
    /// Say this to screen readers.
    Announce(String),
    /// The list closed because its folder is gone.
    Closed(ListScope),
}

/// The model's properties.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // one flag per property
pub(crate) struct Face {
    pub(crate) title: String,
    pub(crate) account: String,
    pub(crate) state: &'static str,
    pub(crate) empty_kind: &'static str,
    pub(crate) empty_title: String,
    pub(crate) empty_note: &'static str,
    pub(crate) empty_action: String,
    pub(crate) focus: &'static str,
    pub(crate) other_label: String,
    pub(crate) filter: &'static str,
    pub(crate) sort: &'static str,
    /// Who the sort by people goes by: "From", or "To" where the rows show whom mail is to.
    pub(crate) people_text: &'static str,
    pub(crate) reversed: bool,
    /// The two directions of the sort, in words.
    pub(crate) order_text: &'static str,
    pub(crate) reversed_text: &'static str,
    pub(crate) conversations: bool,
    pub(crate) can_group: bool,
    pub(crate) sign_in_text: String,
    pub(crate) sign_in_account: String,
    /// The account whose servers the bar's button opens.
    pub(crate) servers_account: String,
    /// For the status bar: "Inbox · 214 messages, 7 unread".
    pub(crate) folder_text: String,
    /// The same in a window with one pane: "Inbox · 7 unread".
    pub(crate) brief_text: String,
    /// Where the selected row is there, while its message is read: "1 of 214".
    pub(crate) position_text: String,
    /// For the reading pane: "214 messages, 7 unread".
    pub(crate) counts: String,
}

/// What is selected. It is known by what it is, not by where it stands; before its row has been
/// read (after `End` in a long list) only the place is known.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Selected {
    top: RowId,
    /// The message under the conversation, when one of them is selected.
    child: Option<RowId>,
}

impl Selected {
    /// What is read when this is selected and can be: the message, or the whole conversation of a
    /// conversation's row, however many of its messages the list has.
    fn target(&self) -> ReadingTarget {
        match self.child.as_ref().unwrap_or(&self.top) {
            RowId::Conversation(key) => ReadingTarget::Conversation(key.clone()),
            RowId::Message(id) => ReadingTarget::Message(*id),
        }
    }
}

/// The open list.
#[derive(Debug)]
struct Open {
    list: ListId,
    view: ListView,
    /// What the core said last; `None` before it answered.
    state: Option<ListState>,
    /// The rows are still those of the list before.
    fresh: bool,
    /// The user chose another filter, tab or sort: say what came of it.
    announce: bool,
    /// It could not be read.
    failed: bool,
    order: Order,
}

/// What the rows of a list are in the order of, and so what its sections say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Order {
    /// When they came.
    Received,
    /// When they are due: the Flagged favourite.
    Due,
    /// When they come back: a Snoozed folder.
    Back,
    /// Not by date.
    Words,
}

impl Open {
    /// The list as the core is asked for it. For it a snoozed message is as old as the time it comes
    /// back at, so the ones that are back first are the oldest; and each comes back by itself.
    fn asked(&self) -> ListView {
        match self.order {
            Order::Back => ListView {
                reversed: !self.view.reversed,
                grouping: Grouping::Messages,
                ..self.view
            },
            _ => self.view,
        }
    }
}

impl Order {
    /// The section of a row, empty when the list has none.
    fn section(self, message: &MessageSummary, calendar: &Calendar) -> String {
        match self {
            Self::Received => calendar.section(message.received_at),
            Self::Due => calendar
                .due_section(message.flag_dates.map(|dates| dates.due))
                .to_owned(),
            Self::Back => calendar
                .back_section(message.snoozed_until.unwrap_or(message.received_at))
                .to_owned(),
            Self::Words => String::new(),
        }
    }

    /// The two directions of the list, in the words of the menu.
    const fn words(self) -> [&'static str; 2] {
        match self {
            Self::Received => ["Newest first", "Oldest first"],
            Self::Due | Self::Back => ["Soonest first", "Latest first"],
            Self::Words => ["A to Z", "Z to A"],
        }
    }
}

/// The window that is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// The first rows of a new list.
    First,
    /// What is held, again, from this row on.
    Again(usize),
    /// On from an end of what is held.
    On(End),
    /// From another place.
    At(usize),
    /// The same, counted from the end of the list.
    AtFromEnd(usize),
}

/// What changed since what is held was read.
#[derive(Debug, Default)]
struct Behind {
    everything: bool,
    /// How many messages; each moves the others by one row at most.
    count: usize,
    messages: HashSet<MessageId>,
    conversations: HashSet<ConversationKey>,
}

impl Behind {
    fn add(&mut self, update: &ListUpdate) {
        match &update.change {
            ListChange::Everything => self.everything = true,
            ListChange::Messages {
                added,
                changed,
                removed,
            } => {
                self.count += added.len() + changed.len() + removed.len();
                self.messages.extend(changed.iter().chain(removed));
            }
        }
        self.conversations
            .extend(update.conversations.iter().cloned());
    }

    fn room(&self) -> usize {
        if self.everything {
            ROOM
        } else {
            self.count.min(ROOM)
        }
    }
}

/// A conversation that is being read: the request, and the messages so far.
#[derive(Debug)]
struct Reads {
    request: u64,
    rows: Vec<ConversationRow>,
}

/// The message list.
#[derive(Debug)]
pub(crate) struct MessagesView {
    data: MailData,
    open: Option<Open>,
    rows: Planned<Item>,
    /// The place of the selected row; `None` while nothing is selected or it is not in the list.
    current: Option<usize>,
    selected: Option<Selected>,
    /// What is being read: what the user selected last. When its row goes because the message was
    /// moved or deleted elsewhere, the selection moves on in the list, but nothing the user did not
    /// choose is opened (and marked as read): the reading pane says what became of it.
    reading: Option<ReadingTarget>,
    /// A message to select as soon as the rows of the list are here.
    wanted: Option<MessageId>,
    /// Where the selected row was when it went, until it is decided what that means.
    lost: Option<usize>,
    /// The conversations the user opened.
    opened: HashSet<RowId>,
    /// Those of them that show all their messages, however many come.
    whole: HashSet<RowId>,
    /// The messages of the others that are not shown.
    folded: HashMap<RowId, Vec<Rc<Item>>>,
    /// The rows on screen, first and last.
    screen: (usize, usize),
    grouping: Grouping,
    /// Several messages selected.
    chosen: Chosen,
    /// The request for the rows of a range that are not held.
    walk: Option<u64>,
    /// What to select once the row that is selected leaves the list by what the user just did.
    after_removing: Option<AfterRemoving>,
    /// The selected draft that only this computer has, for which nothing is read.
    unread_draft: Option<MessageId>,
    /// The messages that left the list since what is held was read.
    removed: Vec<MessageId>,
    /// How often the core said the list changed.
    changes: u64,
    lists: u64,
    requests: u64,
    asked: Option<(u64, Reading)>,
    /// Rows could not be read: not tried again until the user scrolls or the list changes.
    stalled: bool,
    conversations: HashMap<RowId, Reads>,
    behind: Behind,
    /// The day the times and sections were written on.
    written: Option<(i64, super::when::Style)>,
    effects: Vec<Effect>,
}

impl MessagesView {
    pub(crate) fn new(conversations: bool) -> Self {
        Self {
            data: MailData::default(),
            open: None,
            rows: Planned::default(),
            current: None,
            selected: None,
            reading: None,
            wanted: None,
            lost: None,
            opened: HashSet::new(),
            whole: HashSet::new(),
            folded: HashMap::new(),
            screen: (0, 0),
            grouping: grouping(conversations),
            chosen: Chosen::default(),
            walk: None,
            after_removing: None,
            unread_draft: None,
            removed: Vec::new(),
            changes: 0,
            lists: 0,
            requests: 0,
            asked: None,
            stalled: false,
            conversations: HashMap::new(),
            behind: Behind::default(),
            written: None,
            effects: Vec::new(),
        }
    }

    // ----- What the object reads -----

    /// The edits since the last call, for the model to replay.
    pub(crate) fn take_edits(&mut self) -> Vec<Edit<Item>> {
        self.rows.take()
    }

    /// Whether `rows` are what every edit so far makes.
    pub(crate) fn same_rows(&self, rows: &Rows<Item>) -> bool {
        self.rows.rows() == rows
    }

    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// The selected row.
    pub(crate) fn current(&self) -> Option<usize> {
        self.current
    }

    /// What is to be read, and the messages of the rows after it.
    pub(crate) fn reading(&self) -> reading_view::Selection {
        let rows = self.rows.rows();
        let after = self.current.map_or(0, |current| current + 1);
        let ahead = (after..rows.len())
            .map_while(|row| rows.get(row))
            .filter(|item| !item.child() && item.message().draft_here().is_none())
            .take(MAX_AHEAD)
            .map(|item| item.message().id);
        reading_view::Selection {
            target: self.reading.clone(),
            ahead: if self.reading.is_some() {
                ahead.collect()
            } else {
                Vec::new()
            },
            fetching: None,
        }
    }

    pub(crate) fn face(&self) -> Face {
        let mut face = Face {
            state: "loading",
            title: "Inbox".to_owned(),
            filter: "all",
            sort: "date",
            people_text: "From",
            conversations: self.grouping == Grouping::Conversations,
            can_group: true,
            order_text: Order::Received.words()[0],
            reversed_text: Order::Received.words()[1],
            other_label: "Other".to_owned(),
            ..Face::default()
        };
        let Some(open) = &self.open else {
            if let Some(first) = self.data.accounts().first() {
                self.data.name(first.id).clone_into(&mut face.account);
            }
            return face;
        };
        let view = open.view;
        let of = self.account_of(view.scope);
        face.title = self.title(view.scope);
        face.account = of.map_or_else(
            || "All accounts".to_owned(),
            |account| self.data.name(account).to_owned(),
        );
        face.focus = match view.focus {
            None => "",
            Some(Classification::Focused) => "focused",
            Some(Classification::Other) => "other",
        };
        face.filter = filter_name(view.filter);
        face.sort = sort_name(view.sort);
        face.people_text = if self.shows_recipients(view.scope) {
            "To"
        } else {
            "From"
        };
        face.reversed = view.reversed;
        [face.order_text, face.reversed_text] = open.order.words();
        face.can_group = ListView {
            grouping: Grouping::Conversations,
            ..view
        }
        .groups_conversations()
            && open.order != Order::Back;
        if let Some(account) = of.filter(|account| self.data.needs_sign_in(*account)) {
            face.sign_in_text = if self.data.has_password(account) {
                format!("{} to keep up to date.", self.data.needs_words(account))
            } else {
                format!(
                    "Sign in again to keep {} up to date.",
                    self.data.name(account)
                )
            };
            face.sign_in_account = account.to_string();
        } else if let Some((account, (words, can_change))) =
            of.and_then(|account| Some((account, self.data.server_in_network(account)?)))
        {
            face.sign_in_text = words;
            if can_change {
                face.servers_account = account.to_string();
            }
        }
        let state = open.state.unwrap_or_default();
        if let Some(other) = state.other_unread.filter(|other| *other > 0) {
            face.other_label = format!("Other · {other}");
        }
        if open.state.is_some() {
            face.counts = counts(state);
            face.folder_text = format!("{} · {}", face.title, face.counts);
            face.brief_text = format!("{} · {}", face.title, brief(state));
            face.position_text = self.position().unwrap_or_default();
        }
        if open.failed {
            face.state = "empty";
            face.empty_kind = "folder";
            face.empty_title = format!("Couldn't show {}", face.title);
            face.empty_note = "my-mail couldn't read its data on this computer.";
            "Try again".clone_into(&mut face.empty_action);
        } else if self.rows.rows().len() > 0 {
            face.state = "rows";
        } else if !open.fresh && !state.loading {
            face.state = "empty";
            self.say_empty(&mut face, view, state);
        }
        face
    }

    /// What an empty list says (DESIGN §3.1, "States").
    fn say_empty(&self, face: &mut Face, view: ListView, state: ListState) {
        let filtered = match view.filter {
            ListFilter::All => None,
            ListFilter::Unread => Some("No unread messages"),
            ListFilter::Flagged => Some("No flagged messages"),
            ListFilter::ToMe => Some("No messages to you"),
            ListFilter::HasFiles => Some("No messages with files"),
        };
        if let Some(title) = filtered {
            face.empty_kind = "filter";
            title.clone_into(&mut face.empty_title);
            "Show all".clone_into(&mut face.empty_action);
            return;
        }
        match view.focus {
            // What the folder has is all under Other.
            Some(Classification::Focused) if state.messages > 0 => {
                face.empty_kind = "focused";
                "Nothing in Focused".clone_into(&mut face.empty_title);
                face.empty_action = match state.other_unread.unwrap_or(0) {
                    0 => "Show Other".to_owned(),
                    new => format!("{new} new in Other"),
                };
            }
            Some(Classification::Other) => {
                face.empty_kind = "folder";
                "Nothing in Other".clone_into(&mut face.empty_title);
            }
            _ if self.is_inbox(view.scope) => {
                face.empty_kind = "inbox";
                "You're all caught up".clone_into(&mut face.empty_title);
                face.empty_note = "New mail shows up here.";
            }
            _ => {
                face.empty_kind = "folder";
                face.empty_title = format!("Nothing in {}", face.title);
            }
        }
    }

    fn title(&self, scope: ListScope) -> String {
        self.data.name_of(scope).to_owned()
    }

    fn account_of(&self, scope: ListScope) -> Option<AccountId> {
        self.data.account_of(scope)
    }

    fn is_inbox(&self, scope: ListScope) -> bool {
        match scope {
            ListScope::AllInboxes => true,
            ListScope::Folder(id) => self
                .data
                .folder(id)
                .is_some_and(|(_, folder)| folder.role == FolderRole::Inbox),
            _ => false,
        }
    }

    /// Whether the list has the Focused and Other tabs: an Inbox, once all of it is here.
    fn has_tabs(&self, scope: ListScope) -> bool {
        if !self.data.sorts_focused(scope) {
            return false;
        }
        match scope {
            ListScope::AllInboxes => {
                !self.data.accounts().is_empty()
                    && self.data.accounts().iter().all(|account| {
                        self.data
                            .inbox(account.id)
                            .is_some_and(|inbox| inbox.loaded)
                    })
            }
            ListScope::Folder(id) => self
                .data
                .folder(id)
                .is_some_and(|(_, folder)| folder.role == FolderRole::Inbox && folder.loaded),
            _ => false,
        }
    }

    // ----- What the user does -----

    /// Opens a folder or a favourite: every message, in Focused where there are tabs, sorted as
    /// the list before.
    pub(crate) fn open(&mut self, scope: ListScope) {
        let before = self.open.as_ref().map(|open| open.view);
        let view = ListView {
            focus: self.has_tabs(scope).then_some(Classification::Focused),
            sort: before.map_or(SortBy::Date, |view| view.sort),
            reversed: before.is_some_and(|view| view.reversed),
            grouping: self.grouping,
            ..ListView::new(scope)
        };
        let shown = self.open.as_ref().is_some_and(|open| {
            // The folder that is open already keeps its tab.
            open.view.scope == scope && open.view.filter == ListFilter::All && !open.failed
        });
        if !shown {
            self.start(view, false);
        }
    }

    /// Shows the open folder another way.
    fn change(&mut self, change: impl FnOnce(&mut ListView)) {
        let Some(open) = &self.open else {
            return;
        };
        let mut view = open.view;
        change(&mut view);
        if view != open.view {
            self.start(view, true);
        }
    }

    fn start(&mut self, view: ListView, announce: bool) {
        self.start_with(view, announce, true);
        self.current = None;
        self.selected = None;
        self.reading = None;
        self.wanted = None;
        self.opened.clear();
        self.whole.clear();
        self.folded.clear();
        self.forget_chosen();
    }

    fn start_with(&mut self, view: ListView, announce: bool, fresh: bool) {
        self.lists += 1;
        let list = ListId(self.lists);
        let open = Open {
            list,
            view,
            state: None,
            fresh,
            announce,
            failed: false,
            order: self.order_of(view),
        };
        let asked = open.asked();
        self.open = Some(open);
        self.asked = None;
        self.stalled = false;
        self.conversations.clear();
        self.behind = Behind::default();
        self.send(MailCommand::OpenList { list, view: asked });
    }

    /// Whether the rows of a list show whom the mail is to: in Sent Items and Drafts. The store sorts
    /// by the same person.
    fn shows_recipients(&self, scope: ListScope) -> bool {
        let ListScope::Folder(folder) = scope else {
            return false;
        };
        let role = self.data.folder(folder).map(|(_, folder)| folder.role);
        matches!(role, Some(FolderRole::SentItems | FolderRole::Drafts))
    }

    /// What a list like this is in the order of.
    fn order_of(&self, view: ListView) -> Order {
        let snoozed = |folder| {
            let account = self.data.folder(folder).map(|(account, _)| account);
            account
                .and_then(|account| self.data.tree(account)?.snoozed)
                .is_some_and(|snoozed| snoozed == folder)
        };
        match (view.sort, view.scope) {
            (SortBy::Date, ListScope::Flagged) => Order::Due,
            (SortBy::Date, ListScope::Folder(folder)) if snoozed(folder) => Order::Back,
            (SortBy::Date, _) => Order::Received,
            _ => Order::Words,
        }
    }

    pub(crate) fn set_filter(&mut self, name: &str) {
        let Some(filter) = FILTERS.iter().find(|(known, _)| *known == name) else {
            return;
        };
        self.change(|view| view.filter = filter.1);
    }

    pub(crate) fn set_focus(&mut self, name: &str) {
        let focus = match name {
            "focused" => Classification::Focused,
            "other" => Classification::Other,
            _ => return,
        };
        self.change(|view| {
            if view.focus.is_some() {
                view.focus = Some(focus);
            }
        });
    }

    /// The other tab, from the keyboard.
    pub(crate) fn switch_tab(&mut self) {
        self.change(|view| {
            view.focus = view.focus.map(|focus| match focus {
                Classification::Focused => Classification::Other,
                Classification::Other => Classification::Focused,
            });
        });
    }

    pub(crate) fn sort_by(&mut self, name: &str) {
        let Some(sort) = SORTS.iter().find(|(known, _)| *known == name) else {
            return;
        };
        self.change(|view| {
            if view.sort != sort.1 {
                view.sort = sort.1;
                // Each sort starts in its own first direction.
                view.reversed = false;
            }
        });
    }

    pub(crate) fn set_reversed(&mut self, reversed: bool) {
        self.change(|view| view.reversed = reversed);
    }

    /// The user chose conversations or messages: kept, and shown.
    pub(crate) fn set_conversations(&mut self, on: bool) {
        if grouping(on) != self.grouping {
            self.effects.push(Effect::KeepConversations(on));
            self.conversations_chosen(on);
        }
    }

    /// The setting is `on` now, whoever changed it.
    pub(crate) fn conversations_chosen(&mut self, on: bool) {
        if grouping(on) == self.grouping {
            return;
        }
        self.grouping = grouping(on);
        let grouping = self.grouping;
        self.change(|view| view.grouping = grouping);
    }

    pub(crate) fn run_empty_action(&mut self) {
        let Some(open) = &self.open else {
            return;
        };
        let view = open.view;
        if open.failed {
            self.start(view, true);
        } else if view.filter != ListFilter::All {
            self.set_filter("all");
        } else if view.focus == Some(Classification::Focused) {
            self.set_focus("other");
        }
    }

    /// Selects a row.
    pub(crate) fn select(&mut self, index: usize) {
        if index >= self.rows.rows().len() {
            return;
        }
        self.forget_chosen();
        self.chosen.went_to(self.rows.rows(), index);
        self.go_to(index);
    }

    /// Selects a row; what else is selected stays.
    fn go_to(&mut self, index: usize) {
        self.after_removing = None;
        self.current = Some(index);
        self.selected = self.at(index);
        self.read();
    }

    /// Reads what is selected, unless it is a draft that only this computer has: that is read once the
    /// server has it.
    fn read(&mut self) {
        let current = self
            .current_item()
            .filter(|item| item.only_here().is_some());
        self.unread_draft = current.map(|item| item.message().id);
        self.reading = self
            .selected
            .as_ref()
            .filter(|_| self.unread_draft.is_none())
            .map(Selected::target);
    }

    /// "1 of 214": a conversation counts once, and a message in it stands where its conversation does.
    fn position(&self) -> Option<String> {
        let rows = self.rows.rows();
        let at = self.current.filter(|at| *at < rows.len())?;
        Some(format!("{} of {}", rows.top_of(at) + 1, rows.tops()))
    }

    fn current_item(&self) -> Option<&Item> {
        self.rows.rows().get(self.current?)
    }

    fn forget_chosen(&mut self) {
        self.chosen.set_selecting(false);
        self.walk = None;
    }

    // ----- Several messages (DESIGN §3.12) -----

    /// Shows the boxes, or puts them away with what they hold.
    pub(crate) fn set_selecting(&mut self, on: bool) {
        if on != self.chosen.selecting() {
            self.walk = None;
            self.chosen.set_selecting(on);
        }
    }

    /// Selects a row besides the others, or takes it out.
    pub(crate) fn toggle(&mut self, index: usize) {
        self.walk = None;
        self.chosen.toggle(self.rows.rows(), index, self.current);
        self.stand_on(index);
    }

    /// Selects from where the last click was to this row.
    pub(crate) fn extend_to(&mut self, index: usize) {
        self.walk = None;
        self.chosen.extend(self.rows.rows(), index, self.current);
        self.stand_on(index);
        self.read_range();
    }

    /// The keys stand on this row; what is read stays, for the pane shows the selection now.
    fn stand_on(&mut self, index: usize) {
        if self.rows.rows().get(index).is_some() {
            self.after_removing = None;
            self.current = Some(index);
            self.selected = self.at(index);
        }
    }

    /// Selects everything the list holds.
    pub(crate) fn select_all(&mut self) {
        if !self.is_fresh() && self.rows.rows().len() > 0 {
            self.walk = None;
            self.chosen.all();
        }
    }

    /// Asks for the rows of a range that are not held.
    fn read_range(&mut self) {
        let (Some(list), Some(walk)) = (
            self.open.as_ref().map(|open| open.list),
            self.chosen.walk().cloned(),
        ) else {
            self.walk = None;
            return;
        };
        self.requests += 1;
        self.walk = Some(self.requests);
        self.send(MailCommand::RequestWindow {
            list,
            request: self.requests,
            start: if walk.down {
                WindowStart::After(walk.from)
            } else {
                WindowStart::Before(walk.from)
            },
            limit: MAX_WINDOW,
        });
    }

    /// Rows of the range have come.
    fn range_read(&mut self, answer: &WindowAnswer, calendar: &Calendar) {
        self.walk = None;
        let window = match &answer.result {
            Ok(window) => window,
            Err(problem) => {
                tracing::warn!(?problem, "a range of the message list could not be read");
                self.chosen.walk_failed();
                return;
            }
        };
        let mut items = self.items(&window.rows, calendar);
        let down = self.chosen.walk().is_none_or(|walk| walk.down);
        if !down {
            items.reverse();
        }
        let more = if down {
            window.more_after
        } else {
            window.more_before
        };
        let on = self.chosen.walked(items.iter().map(|item| &**item), more);
        if on.is_some() {
            self.read_range();
        }
    }

    /// What a command acts on, and what the rows say about it.
    pub(crate) fn choice(&self) -> Choice {
        let total = self.total();
        if self.chosen.selecting() {
            let list = self.open.as_ref().map(|open| open.list);
            let everything = self.chosen.everything();
            let mut known = facts(self.chosen.held(self.rows.rows()));
            if everything && let Some(total) = total {
                // The drafts of this computer are among them, and are counted apart.
                known.messages = total.saturating_sub(count_of(&known.drafts_here));
            }
            return Choice {
                selection: list.and_then(|list| self.chosen.selection(list)),
                selecting: true,
                everything,
                known,
                total,
            };
        }
        let one = |index| Some((self.selection_of(index)?, self.rows.rows().get(index)?));
        let (selection, known) = match (&self.reading, self.current.and_then(one)) {
            (Some(ReadingTarget::Message(id)), current)
                if current
                    .as_ref()
                    .is_none_or(|(_, item)| item.id != RowId::Message(*id)) =>
            {
                // Shown from outside the list, or its row is not held.
                let known = SelectionFacts {
                    messages: 1,
                    ..SelectionFacts::default()
                };
                (Some(Selection::Messages(vec![*id])), known)
            }
            (_, Some((selection, item))) => (Some(selection), facts(std::iter::once(item))),
            _ => (None, SelectionFacts::default()),
        };
        Choice {
            selection,
            known,
            total,
            ..Choice::default()
        }
    }

    /// How many messages the list holds, when its rows or its folder say so: a list of conversations
    /// that is filtered only counts its rows.
    fn total(&self) -> Option<u32> {
        let open = self.open.as_ref()?;
        let state = open.state?;
        let whole = open.view.filter == ListFilter::All && open.view.focus.is_none();
        match (whole, open.asked().groups_conversations()) {
            (true, _) => Some(state.messages),
            (false, false) => Some(state.rows),
            (false, true) => None,
        }
    }

    /// The draft of a row, when it is one.
    pub(crate) fn draft_at(&self, index: usize) -> Option<RowDraft> {
        let message = self.rows.rows().get(index)?.message();
        let there = || message.draft.then_some(RowDraft::Message(message.id));
        message.draft_here().map(RowDraft::Here).or_else(there)
    }

    /// The draft of a row that a click opens at once: there is nothing of it to read.
    pub(crate) fn draft_here_at(&self, index: usize) -> Option<DraftId> {
        self.rows.rows().get(index)?.only_here()
    }

    /// The row alone, whatever is selected.
    pub(crate) fn choice_of(&self, index: usize) -> Option<Choice> {
        let item = self.rows.rows().get(index)?;
        Some(Choice {
            selection: Some(self.selection_of(index)?),
            known: facts(std::iter::once(item)),
            ..Choice::default()
        })
    }

    fn selection_of(&self, index: usize) -> Option<Selection> {
        let list = self.open.as_ref()?.list;
        let item = self.rows.rows().get(index)?;
        let id = vec![item.message().id];
        let (rows, messages) = if item.child() {
            (Vec::new(), id)
        } else {
            (id, Vec::new())
        };
        Some(Selection::Rows {
            list,
            rows,
            messages,
            up_to: None,
        })
    }

    /// Whether the row is one of several selected.
    pub(crate) fn chosen(&self, index: usize) -> bool {
        self.chosen.has(self.rows.rows(), index)
    }

    /// What the quick actions of the held rows go by.
    pub(crate) fn row_marks(&self) -> (usize, Vec<RowMarks>) {
        let rows = self.rows.rows();
        let marks = rows.held().iter().map(|item| RowMarks {
            flagged: item.shown.flagged,
            here: item.only_here().is_some(),
        });
        (rows.before(), marks.collect())
    }

    /// Whether everything that is flagged is shown: its rows say when they are due.
    pub(crate) fn shows_flagged(&self) -> bool {
        self.open_list().scope == Some(ListScope::Flagged)
    }

    /// How often the core said the list changed.
    pub(crate) fn changes(&self) -> u64 {
        self.changes
    }

    /// The user takes what is selected out of the list: afterwards the setting says what is
    /// selected.
    pub(crate) fn taken_out(&mut self, after: AfterRemoving) {
        if self.chosen.selecting() {
            self.forget_chosen();
        }
        self.after_removing = Some(after);
    }

    /// The open list: where it is, how many of it are unread, whether it has tabs.
    pub(crate) fn open_list(&self) -> OpenList {
        self.open
            .as_ref()
            .map_or_else(OpenList::default, |open| OpenList {
                scope: Some(open.view.scope),
                unread: open.state.map_or(0, |state| state.unread),
                tabs: open.view.focus.is_some(),
            })
    }

    /// Shows a message from outside the list (a notification): at once in the reading pane, and
    /// selected in the list when it is, or comes, among the rows that are held.
    pub(crate) fn open_message(&mut self, message: MessageId) {
        if self.is_fresh() {
            self.wanted = Some(message);
        } else if self.select_message(message) {
            return;
        }
        self.current = None;
        self.selected = None;
        self.reading = Some(ReadingTarget::Message(message));
    }

    /// Selects the row of a message; false when it is not held.
    fn select_message(&mut self, message: MessageId) -> bool {
        let rows = self.rows.rows();
        let row = (0..rows.len()).find(|row| {
            rows.get(*row)
                .is_some_and(|item| item.message().id == message)
        });
        if let Some(row) = row {
            self.select(row);
            self.effects.push(Effect::Reveal(Some(row)));
        }
        row.is_some()
    }

    /// "Next message" and "Previous message".
    pub(crate) fn step(&mut self, step: isize) {
        let count = self.rows.rows().len();
        if count == 0 || self.is_fresh() {
            return;
        }
        let to = match self.current {
            None => 0,
            Some(current) => current.saturating_add_signed(step).min(count - 1),
        };
        self.select(to);
        self.effects.push(Effect::Reveal(Some(to)));
    }

    /// Opens or closes a conversation.
    pub(crate) fn set_expanded(&mut self, index: usize, expanded: bool, calendar: &Calendar) {
        let rows = self.rows.rows();
        let Some(item) = rows.get(index).filter(|item| !item.child()) else {
            return;
        };
        let id = item.id.clone();
        if expanded {
            if item.shown.count > 1 && !self.is_fresh() && !rows.open(index) {
                self.opened.insert(id.clone());
                self.read_conversation(&id);
            }
        } else {
            self.opened.remove(&id);
            self.whole.remove(&id);
            self.folded.remove(&id);
            self.conversations.remove(&id);
            self.rows.set_children(index - rows.before(), Vec::new());
        }
        self.settle(calendar);
    }

    /// Shows the rest of the conversation that `index` is the last shown message of.
    pub(crate) fn unfold(&mut self, index: usize, calendar: &Calendar) {
        let top = self.conversation_row(index);
        let rows = self.rows.rows();
        let Some(id) = rows.get(top).map(|item| item.id.clone()) else {
            return;
        };
        let Some(rest) = self.folded.remove(&id) else {
            return;
        };
        let at = top - rows.before();
        let mut children: Vec<Rc<Item>> = rows.children(at).to_vec();
        if let Some(last) = children.last_mut() {
            Rc::make_mut(last).more = 0;
        }
        children.extend(rest);
        self.rows.set_children(at, children);
        self.whole.insert(id);
        // What was folded may have been written on another day: it is written again.
        if let Some((day, _)) = &mut self.written {
            *day = i64::MIN;
        }
        self.settle(calendar);
    }

    /// The row of the conversation the row is in: itself, unless it is a message under one.
    pub(crate) fn conversation_row(&self, index: usize) -> usize {
        let rows = self.rows.rows();
        (0..=index)
            .rev()
            .find(|at| !rows.get(*at).is_some_and(Row::child))
            .unwrap_or(index)
    }

    /// The rows on screen.
    pub(crate) fn show_rows(&mut self, first: usize, last: usize, calendar: &Calendar) {
        let count = self.rows.rows().len();
        if count == 0 || first > last {
            return;
        }
        let screen = (first.min(count - 1), last.min(count - 1));
        if self.screen != screen {
            self.screen = screen;
            self.stalled = false;
        }
        self.settle(calendar);
    }

    // ----- What the core says -----

    /// Takes in an event of the core.
    pub(crate) fn apply(&mut self, event: &Event, calendar: &Calendar) {
        if self.data.apply(event) {
            if self.data.accounts().is_empty() && matches!(event, Event::Accounts(_)) {
                self.close();
            }
            self.settle_tabs();
            self.settle(calendar);
            return;
        }
        let Event::Mail(event) = event else {
            return;
        };
        match event {
            MailEvent::ListChanged(update) if self.is_open(update.list) => self.changed(update),
            MailEvent::ListClosed { list, reason } if self.is_open(*list) => {
                self.list_closed(reason);
            }
            MailEvent::Window(answer)
                if self.is_open(answer.list) && self.walk == Some(answer.request) =>
            {
                self.range_read(answer, calendar);
            }
            MailEvent::Window(answer) if self.is_open(answer.list) => {
                self.window(answer, calendar);
            }
            MailEvent::Conversation(answer) if self.is_open(answer.list) => {
                self.conversation(answer, calendar);
            }
            _ => return,
        }
        self.settle(calendar);
    }

    /// Time went by: "today" may be another day.
    pub(crate) fn tick(&mut self, calendar: &Calendar) {
        self.settle(calendar);
    }

    fn is_open(&self, list: ListId) -> bool {
        self.open.as_ref().is_some_and(|open| open.list == list)
    }

    fn is_fresh(&self) -> bool {
        self.open.as_ref().is_none_or(|open| open.fresh)
    }

    /// The last account left: there is no list.
    fn close(&mut self) {
        self.open = None;
        self.asked = None;
        self.conversations.clear();
        self.current = None;
        self.selected = None;
        self.reading = None;
        self.wanted = None;
        self.opened.clear();
        self.whole.clear();
        self.folded.clear();
        self.forget_chosen();
        self.rows.replace(Vec::new(), 0);
    }

    /// The first load is over, or the user switched them on: the tabs appear, and the rows on screen that are in Focused stay. Nothing
    /// sorts the mail any more: they go, and all of it is one list.
    fn settle_tabs(&mut self) {
        let Some(open) = &self.open else {
            return;
        };
        let mut view = open.view;
        view.focus = match view.focus {
            Some(_) if !self.data.sorts_focused(view.scope) => None,
            None if self.has_tabs(view.scope) => Some(Classification::Focused),
            _ => return,
        };
        let fresh = open.fresh;
        self.start_with(view, false, fresh);
    }

    fn list_closed(&mut self, reason: &ListClosed) {
        let Some(open) = &mut self.open else {
            return;
        };
        self.asked = None;
        self.conversations.clear();
        if *reason == ListClosed::FolderGone {
            let scope = open.view.scope;
            self.close();
            self.effects.push(Effect::Closed(scope));
        } else {
            self.fail();
        }
    }

    /// The list cannot be read: that is said in its place.
    fn fail(&mut self) {
        if let Some(open) = &mut self.open {
            open.failed = true;
            open.fresh = false;
            self.current = None;
            self.selected = None;
            self.reading = self.wanted.take().map(ReadingTarget::Message);
            self.rows.replace(Vec::new(), 0);
            self.forget_chosen();
        }
    }

    fn changed(&mut self, update: &ListUpdate) {
        let Some(open) = &mut self.open else {
            return;
        };
        open.state = Some(update.state);
        if open.failed {
            return;
        }
        self.stalled = false;
        self.changes += 1;
        if let ListChange::Messages { removed, .. } = &update.change {
            self.removed.extend(removed);
        }
        self.behind.add(update);
        self.read_again();
    }

    /// Reads what is held again, if anything about it may have changed.
    fn read_again(&mut self) {
        let Some(open) = &self.open else {
            return;
        };
        let Some(state) = open.state else {
            return;
        };
        let total = count(state.rows);
        if total == 0 {
            self.asked = None;
            if open.fresh {
                self.first_rows(Vec::new(), 0);
            } else {
                self.rows.refresh(0, Vec::new(), 0);
                self.caught_up();
            }
            return;
        }
        if open.fresh {
            self.ask(Reading::First, WindowStart::Offset(0), FIRST);
            return;
        }
        let rows = self.rows.rows();
        let nothing = !self.behind.everything
            && self.behind.count == 0
            && self.behind.conversations.is_empty();
        if nothing && rows.tops() == total {
            return;
        }
        let held = if rows.held().is_empty() {
            self.wanted()
        } else {
            rows.before()..rows.before() + rows.held_tops()
        };
        // Room for as many rows as can have come above, and as many below.
        let mut room = self.behind.room();
        let most = MAX_WINDOW.saturating_sub(held.len()) / 2;
        if rows.tops() != total {
            room = room.max(rows.tops().abs_diff(total));
        }
        let start = held.start.saturating_sub(room.min(most));
        let end = (held.end + room.min(most)).max(start + FIRST);
        self.ask(
            Reading::Again(start),
            WindowStart::Offset(offset(start)),
            end - start,
        );
    }

    fn window(&mut self, answer: &WindowAnswer, calendar: &Calendar) {
        let Some((request, reading)) = self.asked else {
            return;
        };
        if request != answer.request {
            tracing::debug!("a window that is not wanted any more was dropped");
            return;
        }
        self.asked = None;
        let window = match &answer.result {
            Ok(window) => window,
            Err(problem) => {
                tracing::warn!(?problem, "rows of the message list could not be read");
                self.stalled = true;
                if self.is_fresh() {
                    self.fail();
                }
                return;
            }
        };
        let items = self.items(&window.rows, calendar);
        let counted = self
            .open
            .as_ref()
            .and_then(|open| open.state)
            .map_or(0, |state| count(state.rows));
        // How long the list is: the window knows best when it reaches the end.
        let total = |start: usize| {
            if window.more_after {
                counted.max(start + items.len() + 1)
            } else {
                start + items.len()
            }
        };
        match reading {
            Reading::First => {
                let total = total(0);
                self.first_rows(items, total);
            }
            Reading::Again(start) if items.is_empty() && start > 0 => {
                // The list is shorter than where it was read from.
                let start = counted.min(start).saturating_sub(FIRST);
                self.ask(
                    Reading::Again(start),
                    WindowStart::Offset(offset(start)),
                    MAX_WINDOW,
                );
            }
            Reading::Again(start) => {
                let total = total(start);
                self.rename(&items);
                self.rows.refresh(start, items, total);
                self.caught_up();
            }
            Reading::On(end) => {
                let more = match end {
                    End::Top => window.more_before,
                    End::Bottom => window.more_after,
                };
                let more = more && !items.is_empty();
                self.rows.extend(end, items, more);
            }
            // The list became shorter; the core is about to say so.
            Reading::At(_) | Reading::AtFromEnd(_) if items.is_empty() => self.stalled = true,
            Reading::At(start) => self.rows.place(start, items),
            Reading::AtFromEnd(rest) => {
                let end = self.rows.rows().tops().saturating_sub(rest);
                let start = end.saturating_sub(items.len());
                self.rows.place(start, items);
            }
        }
    }

    /// A draft that the server has now is in a conversation, and its row is called by that. It is the same
    /// row all the same: what is selected and where the keys are stays.
    fn rename(&mut self, items: &[Rc<Item>]) {
        let rows = self.rows.rows();
        let mut names: HashMap<RowId, RowId> = HashMap::new();
        for held in rows.held() {
            if held.child() || held.message().draft_here().is_none() {
                continue;
            }
            let same = |item: &&Rc<Item>| item.message().id == held.message().id;
            if let Some(new) = items.iter().find(same)
                && new.id != held.id
                && rows.find(&new.id).is_none()
            {
                names.insert(held.id.clone(), new.id.clone());
            }
        }
        if names.is_empty() {
            return;
        }
        self.rows.renew(|item, _| {
            let id = names.get(&item.id).filter(|_| !item.child())?.clone();
            Some(Item { id, ..item.clone() })
        });
        if let Some(selected) = &mut self.selected
            && let Some(name) = names.get(&selected.top)
        {
            selected.top = name.clone();
        }
        self.chosen.rename(&names);
    }

    /// The rows of a new list have come.
    fn first_rows(&mut self, items: Vec<Rc<Item>>, total: usize) {
        self.rows.replace(items, total);
        self.behind = Behind::default();
        self.screen = (0, 0);
        self.current = None;
        self.selected = None;
        self.reading = None;
        self.lost = None;
        // The places of the rows before mean nothing here.
        self.rows.take_signals();
        let announce = self.open.as_mut().is_some_and(|open| {
            open.fresh = false;
            std::mem::take(&mut open.announce)
        });
        self.effects.push(Effect::Reveal(None));
        if announce {
            let words = self.summary(total);
            self.effects.push(Effect::Announce(words));
        }
        if let Some(message) = self.wanted.take()
            && !self.select_message(message)
        {
            // It is further down, or was moved meanwhile: it is read all the same.
            self.reading = Some(ReadingTarget::Message(message));
        }
    }

    /// What a screen reader hears when the user filtered or sorted the list.
    fn summary(&self, rows: usize) -> String {
        let face = self.face();
        if face.state == "empty" {
            return face.empty_title;
        }
        let grouped = self
            .open
            .as_ref()
            .is_some_and(|open| open.asked().groups_conversations());
        match (rows, grouped) {
            (1, true) => "1 conversation".to_owned(),
            (rows, true) => format!("{rows} conversations"),
            (1, false) => "1 message".to_owned(),
            (rows, false) => format!("{rows} messages"),
        }
    }

    /// What is held is as the core said last: the conversations that may have changed are read
    /// again.
    fn caught_up(&mut self) {
        let behind = std::mem::take(&mut self.behind);
        self.find_selected(&behind);
        let removed = std::mem::take(&mut self.removed);
        self.chosen.follow(self.rows.rows(), &removed);
        let rows = self.rows.rows();
        let mut again = Vec::new();
        for (at, item) in rows.held().iter().enumerate() {
            if item.child() {
                continue;
            }
            let children = rows.children(at);
            if children.is_empty() {
                continue;
            }
            let named = match &item.id {
                RowId::Conversation(key) => behind.conversations.contains(key),
                RowId::Message(_) => false,
            };
            let folded = self.folded.get(&item.id).map_or(&[][..], Vec::as_slice);
            let touched = children
                .iter()
                .chain(folded)
                .any(|child| behind.messages.contains(&child.message().id));
            let known = children.len() + folded.len();
            if behind.everything || named || touched || count(item.shown.count) != known {
                again.push(item.id.clone());
            }
        }
        for id in again {
            self.read_conversation(&id);
        }
    }

    fn conversation(&mut self, answer: &ConversationAnswer, calendar: &Calendar) {
        let id = RowId::Conversation(answer.conversation.clone());
        let Some(reads) = self.conversations.get_mut(&id) else {
            return;
        };
        if reads.request != answer.request {
            return;
        }
        let window = match &answer.result {
            Ok(window) => window,
            Err(problem) => {
                tracing::warn!(?problem, "a conversation could not be read");
                self.conversations.remove(&id);
                self.opened.remove(&id);
                return;
            }
        };
        reads.rows.extend(window.rows.iter().cloned());
        if let Some(last) = window.rows.last().filter(|_| window.more_after) {
            let start = WindowStart::After(last.key.clone());
            self.requests += 1;
            reads.request = self.requests;
            let request = self.requests;
            self.ask_conversation(answer.conversation.clone(), request, start);
            return;
        }
        let Some(reads) = self.conversations.remove(&id) else {
            return;
        };
        let Some(at) = self.rows.rows().find(&id) else {
            return;
        };
        // One message is no conversation (any more).
        let mut rows: Vec<Rc<Item>> = if reads.rows.len() > 1 {
            reads
                .rows
                .into_iter()
                .map(|row| {
                    Rc::new(Item {
                        id: RowId::Message(row.message.id),
                        shown: message_text::inside(&row.message, row.own, calendar),
                        section: self.rows.rows().held()[at].section.clone(),
                        section_start: false,
                        more: 0,
                        source: Source::Under(Box::new(row)),
                    })
                })
                .collect()
        } else {
            self.opened.remove(&id);
            self.whole.remove(&id);
            Vec::new()
        };
        // One that is open and shows everything keeps doing so when it grows.
        let folded = self.folded.remove(&id).is_some();
        if !folded && !rows.is_empty() && !self.rows.rows().children(at).is_empty() {
            self.whole.insert(id.clone());
        }
        if rows.len() >= LONG && !self.whole.contains(&id) {
            let rest = rows.split_off(FIRST_SHOWN);
            if let Some(last) = rows.last_mut() {
                Rc::make_mut(last).more = rest.len();
            }
            self.folded.insert(id, rest);
        }
        self.rows.set_children(at, rows);
    }

    // ----- Asking -----

    fn send(&mut self, command: MailCommand) {
        self.effects.push(Effect::Send(command));
    }

    fn ask(&mut self, reading: Reading, start: WindowStart, limit: usize) {
        let Some(list) = self.open.as_ref().map(|open| open.list) else {
            return;
        };
        self.requests += 1;
        self.asked = Some((self.requests, reading));
        self.send(MailCommand::RequestWindow {
            list,
            request: self.requests,
            start,
            limit: limit.min(MAX_WINDOW),
        });
    }

    fn read_conversation(&mut self, id: &RowId) {
        let RowId::Conversation(key) = id else {
            return;
        };
        self.requests += 1;
        let request = self.requests;
        self.conversations.insert(
            id.clone(),
            Reads {
                request,
                rows: Vec::new(),
            },
        );
        self.ask_conversation(key.clone(), request, WindowStart::Offset(0));
    }

    fn ask_conversation(
        &mut self,
        conversation: ConversationKey,
        request: u64,
        start: WindowStart,
    ) {
        if let Some(list) = self.open.as_ref().map(|open| open.list) {
            self.send(MailCommand::RequestConversation {
                list,
                request,
                conversation,
                start,
                limit: MAX_WINDOW,
            });
        }
    }

    /// The top rows that should be held for what is on screen.
    fn wanted(&self) -> Range<usize> {
        let rows = self.rows.rows();
        let first = rows.top_of(self.screen.0);
        let last = rows.top_of(self.screen.1);
        first.saturating_sub(READ_AHEAD)..(last + READ_AHEAD + 1).min(rows.tops())
    }

    /// Asks for the rows that are missing around the screen, one window at a time.
    fn read_on(&mut self) {
        let failed = self.open.as_ref().is_none_or(|open| open.failed);
        if self.asked.is_some()
            || self.stalled
            || failed
            || self.is_fresh()
            || self.rows.rows().len() == 0
        {
            return;
        }
        let wanted = self.wanted();
        let rows = self.rows.rows();
        let held = rows.before()..rows.before() + rows.held_tops();
        let first = rows.held().first().map(|row| row.key().clone());
        let last = rows
            .held()
            .iter()
            .rev()
            .find(|row| !row.child())
            .map(|row| row.key().clone());
        let (Some(first), Some(last)) = (first, last) else {
            self.jump(&wanted);
            return;
        };
        if wanted.end > held.end {
            let step = wanted.end - held.end;
            if step <= STEP {
                self.ask(Reading::On(End::Bottom), WindowStart::After(last), step);
                return;
            }
        } else if wanted.start < held.start {
            let step = held.start - wanted.start;
            if step <= STEP {
                self.ask(Reading::On(End::Top), WindowStart::Before(first), step);
                return;
            }
        } else {
            return;
        }
        self.jump(&wanted);
    }

    /// Reads another place of the list, from the end that is nearer.
    fn jump(&mut self, wanted: &Range<usize>) {
        let total = self.rows.rows().tops();
        if wanted.start > total / 2 {
            let rest = total - wanted.end;
            self.ask(
                Reading::AtFromEnd(rest),
                WindowStart::OffsetFromEnd(offset(rest)),
                wanted.len(),
            );
        } else {
            self.ask(
                Reading::At(wanted.start),
                WindowStart::Offset(offset(wanted.start)),
                wanted.len(),
            );
        }
    }

    // ----- After every change -----

    /// Brings everything that follows from the rows up to date.
    fn settle(&mut self, calendar: &Calendar) {
        self.find_selected(&Behind::default());
        self.trim();
        self.write(calendar);
        self.open_again();
        self.find_selected(&Behind::default());
        self.read_on();
    }

    /// Moves the places that are kept along with the rows.
    fn follow_edits(&mut self) {
        for signal in self.rows.take_signals() {
            self.chosen.moved(signal);
            match self.current.map(|current| signal.follow(current)) {
                Some(Ok(current)) => self.current = Some(current),
                Some(Err(place)) => {
                    self.current = None;
                    self.lost = Some(place);
                }
                None => {
                    self.lost = self
                        .lost
                        .map(|lost| signal.follow(lost).unwrap_or_else(|place| place));
                }
            }
            let place = |index| signal.follow(index).unwrap_or_else(|place| place);
            // At the very top, new rows are shown as they come.
            if self.screen.0 > 0 {
                self.screen.0 = place(self.screen.0);
            }
            self.screen.1 = place(self.screen.1);
        }
        let end = self.rows.rows().len().saturating_sub(1);
        self.screen = (self.screen.0.min(end), self.screen.1.min(end));
    }

    /// Finds what is selected where it stands now.
    ///
    /// When a message under a conversation is gone, or the conversation was closed, the
    /// conversation is selected. When the row itself is gone, the one that took its place is (the
    /// next older one, as after deleting), unless it only moved to where nothing is held: then it
    /// stays selected, and shows again when its row is read.
    fn find_selected(&mut self, behind: &Behind) {
        self.follow_edits();
        let lost = self.lost.take();
        let rows = self.rows.rows();
        let Some(selected) = &mut self.selected else {
            // Selected by its place: now it may be known what it is.
            self.selected = self.current.and_then(|current| self.at(current));
            if self.selected.is_some() {
                self.read();
            }
            return;
        };
        if let Some(at) = rows.find(&selected.top) {
            let place = rows.before() + at;
            let child = selected.child.as_ref().and_then(|child| {
                let mut children = rows.children(at).iter();
                children.position(|row| row.id() == child)
            });
            if let Some(child) = child {
                self.current = Some(place + 1 + child);
            } else {
                selected.child = None;
                self.current = Some(place);
            }
            let saved = self.current_item().is_some_and(|item| {
                Some(item.message().id) == self.unread_draft && item.only_here().is_none()
            });
            if saved {
                self.read();
            }
            return;
        }
        let Some(lost) = lost else {
            // Another row stands in its place now.
            if self
                .current
                .is_some_and(|current| rows.get(current).is_some())
            {
                self.current = None;
            }
            return;
        };
        let moved = match &selected.top {
            // Unless the user took it out: a change of just before that is told together with it.
            RowId::Conversation(key) => {
                self.after_removing.is_none() && behind.conversations.contains(key)
            }
            RowId::Message(_) => false,
        };
        if moved {
            self.current = None;
            return;
        }
        let after = self.after_removing.take();
        let next = match after {
            // Rows under a conversation belong to another message: the one before is its own row.
            Some(AfterRemoving::Previous) => lost.saturating_sub(1),
            _ => lost,
        };
        self.current = match rows.len() {
            0 => None,
            _ if after == Some(AfterRemoving::Nothing) => None,
            count => Some(next.min(count - 1)),
        };
        self.selected = self.current.and_then(|current| self.at(current));
        // The user did this: the setting says what is opened now. What was moved elsewhere opens
        // nothing by itself.
        if after.is_some() {
            self.read();
        }
    }

    /// What the row at `index` is, when it is held.
    fn at(&self, index: usize) -> Option<Selected> {
        let rows = self.rows.rows();
        let item = rows.get(index)?;
        if !item.child() {
            return Some(Selected {
                top: item.id.clone(),
                child: None,
            });
        }
        Some(Selected {
            top: rows.get(self.conversation_row(index))?.id.clone(),
            child: Some(item.id.clone()),
        })
    }

    /// Lets go of rows far from the screen.
    fn trim(&mut self) {
        let rows = self.rows.rows();
        let first = rows.top_of(self.screen.0);
        let last = rows.top_of(self.screen.1);
        if self.asked.is_some() || rows.held_tops() <= last - first + 1 + 2 * KEPT + READ_AHEAD {
            return;
        }
        self.rows.trim(first, last, KEPT);
        self.follow_edits();
        // A conversation that was let go closes; the message selected in it leaves the selection
        // to the conversation, whose row is the one before.
        if let Some(lost) = self.lost.take()
            && let Some(selected) = &mut self.selected
        {
            selected.child = None;
            self.current = lost.checked_sub(1);
        }
    }

    /// Opens the conversations that were open when their rows were let go.
    fn open_again(&mut self) {
        if self.opened.is_empty() {
            return;
        }
        let rows = self.rows.rows();
        let closed: Vec<RowId> = rows
            .held()
            .iter()
            .enumerate()
            .filter(|(at, item)| {
                !item.child()
                    && self.opened.contains(&item.id)
                    && !self.conversations.contains_key(&item.id)
                    && rows.children(*at).is_empty()
            })
            .map(|(_, item)| item.id.clone())
            .collect();
        for id in closed {
            self.read_conversation(&id);
        }
    }

    /// Writes the sections, and on another day the times, of the held rows.
    fn write(&mut self, calendar: &Calendar) {
        let order = self
            .open
            .as_ref()
            .map_or(Order::Received, |open| open.order);
        let day = calendar.day();
        let new_day = self
            .written
            .replace(day)
            .is_some_and(|before| before != day);
        let first_is_top = self.rows.rows().before() == 0;
        let data = &self.data;
        self.rows.renew(|item, above| {
            let mut new = item.clone();
            if new_day {
                new = again(data, item, calendar);
                new.section = order.section(item.message(), calendar);
            }
            if item.child() {
                new.section = above.map_or_else(String::new, |top| top.section.clone());
            } else {
                new.section_start = !new.section.is_empty()
                    && above.map_or(first_is_top, |above| above.section != new.section);
            }
            Some(new)
        });
    }

    fn items(&self, rows: &[ListRow], calendar: &Calendar) -> Vec<Rc<Item>> {
        let order = self.open.as_ref().map_or(Order::Words, |open| open.order);
        let place = |folder: FolderId| match &self.open {
            Some(open) => open.view.scope.place(folder),
            None => folder.into(),
        };
        rows.iter()
            .map(|row| {
                let id = match (&row.conversation, &row.message.conversation) {
                    (Some(_), Some(conversation)) => RowId::Conversation(ConversationKey {
                        place: place(row.message.folder),
                        conversation: conversation.clone(),
                    }),
                    _ => RowId::Message(row.message.id),
                };
                Rc::new(Item {
                    id,
                    shown: top_text(&self.data, row, calendar),
                    section: order.section(&row.message, calendar),
                    section_start: false,
                    more: 0,
                    source: Source::Top(Box::new(row.clone())),
                })
            })
            .collect()
    }
}

/// A list's row in words.
fn top_text(data: &MailData, row: &ListRow, calendar: &Calendar) -> Shown {
    let message = &row.message;
    let role = data.folder(message.folder).map(|(_, folder)| folder.role);
    let own = data
        .account(message.account)
        .map_or("", |account| account.address.as_str());
    message_text::row(message, row.conversation.as_ref(), role, own, calendar)
}

/// The item with its words written again.
fn again(data: &MailData, item: &Item, calendar: &Calendar) -> Item {
    Item {
        shown: match &item.source {
            Source::Top(row) => top_text(data, row, calendar),
            Source::Under(row) => message_text::inside(&row.message, row.own, calendar),
        },
        ..item.clone()
    }
}

const FILTERS: [(&str, ListFilter); 5] = [
    ("all", ListFilter::All),
    ("unread", ListFilter::Unread),
    ("flagged", ListFilter::Flagged),
    ("to-me", ListFilter::ToMe),
    ("has-files", ListFilter::HasFiles),
];

const SORTS: [(&str, SortBy); 3] = [
    ("date", SortBy::Date),
    ("from", SortBy::From),
    ("subject", SortBy::Subject),
];

fn filter_name(filter: ListFilter) -> &'static str {
    named(&FILTERS, &filter)
}

fn sort_name(sort: SortBy) -> &'static str {
    named(&SORTS, &sort)
}

fn named<T: PartialEq>(names: &[(&'static str, T)], value: &T) -> &'static str {
    names
        .iter()
        .find(|(_, known)| known == value)
        .map_or("", |(name, _)| name)
}

fn grouping(conversations: bool) -> Grouping {
    if conversations {
        Grouping::Conversations
    } else {
        Grouping::Messages
    }
}

/// "214 messages, 7 unread".
fn counts(state: ListState) -> String {
    let messages = messages(state);
    match state.unread {
        0 => messages,
        unread => format!("{messages}, {unread} unread"),
    }
}

/// "7 unread", or "214 messages" when all are read.
fn brief(state: ListState) -> String {
    match state.unread {
        0 => messages(state),
        unread => format!("{unread} unread"),
    }
}

fn messages(state: ListState) -> String {
    match state.messages {
        1 => "1 message".to_owned(),
        messages => format!("{messages} messages"),
    }
}

fn count(rows: u32) -> usize {
    usize::try_from(rows).unwrap_or(usize::MAX)
}

fn count_of(drafts: &[DraftId]) -> u32 {
    u32::try_from(drafts.len()).unwrap_or(u32::MAX)
}

fn offset(rows: usize) -> u32 {
    u32::try_from(rows).unwrap_or(u32::MAX)
}

/// What rows say about the messages they stand for, until the core has counted.
fn facts<'a>(items: impl Iterator<Item = &'a Item>) -> SelectionFacts {
    facts_of(items.map(|item| {
        let message = item.message();
        let (count, unread) = match &item.source {
            Source::Top(row) => row
                .conversation
                .as_ref()
                .map_or((1, u32::from(!message.read)), |all| {
                    (all.count.max(1), all.unread)
                }),
            Source::Under(_) => (1, u32::from(!message.read)),
        };
        RowFacts {
            message,
            count,
            unread,
            flagged: item.shown.flagged,
        }
    }))
}

/// A row, for what is known about the selection.
pub(crate) struct RowFacts<'a> {
    pub(crate) message: &'a MessageSummary,
    /// How many messages it stands for, and how many of them are unread.
    pub(crate) count: u32,
    pub(crate) unread: u32,
    pub(crate) flagged: bool,
}

/// What is known about the messages of these rows.
pub(crate) fn facts_of<'a>(rows: impl Iterator<Item = RowFacts<'a>>) -> SelectionFacts {
    let mut facts = SelectionFacts::default();
    let mut places: Option<(Option<AccountId>, Option<FolderId>)> = None;
    for row in rows {
        let RowFacts {
            message,
            mut count,
            unread,
            flagged,
        } = row;
        if let Some(draft) = message.draft_here() {
            facts.drafts_here.push(draft);
            count -= 1;
            if count == 0 {
                continue;
            }
        }
        facts.messages += count;
        facts.unread += unread;
        if flagged {
            facts.flagged += count;
        }
        match message.classification {
            Classification::Focused => facts.focused += count,
            Classification::Other => facts.other += count,
        }
        if message.snoozed_until.is_some() {
            facts.snoozed += count;
        }
        for name in &message.categories {
            match facts.categories.iter_mut().find(|(known, _)| known == name) {
                Some((_, messages)) => *messages += count,
                None => facts.categories.push((name.clone(), count)),
            }
        }
        let (account, folder) = (Some(message.account), Some(message.folder));
        places = Some(match places {
            None => {
                if count == 1 {
                    facts.subject = Some(message.subject.clone());
                    facts.hides_subject = message.hides_subject;
                    facts.flag_dates = message.flag_dates;
                    facts.snoozed_until = message.snoozed_until;
                }
                (account, folder)
            }
            Some(before) => {
                facts.subject = None;
                facts.hides_subject = false;
                facts.flag_dates = None;
                facts.snoozed_until = None;
                (
                    before.0.filter(|one| Some(*one) == account),
                    before.1.filter(|one| Some(*one) == folder),
                )
            }
        });
    }
    (facts.account, facts.folder) = places.unwrap_or_default();
    facts
}

#[cfg(test)]
#[path = "messages_view_tests.rs"]
mod tests;
