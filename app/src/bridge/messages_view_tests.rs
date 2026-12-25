//! The message list against [`World`], a small core that answers its commands from a list of
//! messages, one answer at a time and in order, as the real one does. [`Run`] stands for the model
//! object: it replays every edit on rows of its own and checks what Qt would be told.

use std::collections::VecDeque;

use my_mail_core::{
    AccountKind, AccountSummary, Activity, ConversationId, ConversationSummary, ConversationWindow,
    ProblemKind, Window, WindowProblem,
};
use my_mail_model::ServerId;
use proptest::prelude::*;

use super::super::list_rows::Signal;
use super::super::mail_data::tests::{
    account, activity, favourites, folder, folder_id, sync, tree,
};
use super::super::message_text::tests::message;
use super::super::when::tests::{NOW, calendar};
use super::*;

const MINUTE: i64 = 60_000;
const DAY: i64 = 24 * 60 * MINUTE;
const INBOX: i64 = 1;
const ARCHIVE: i64 = 2;

/// A message of the world.
#[derive(Debug, Clone)]
struct Mail {
    id: i64,
    folder: i64,
    /// How long before [`NOW`] it came.
    back: i64,
    /// The messages of one number are a conversation.
    talk: i64,
    read: bool,
    other: bool,
    /// A draft that only this computer has, in no conversation.
    here: bool,
}

/// The core.
struct World {
    account: AccountSummary,
    mail: Vec<Mail>,
    open: Option<(ListId, ListView)>,
    loading: bool,
    /// The database fails.
    broken: bool,
    /// Commands not answered yet.
    asked: VecDeque<MailCommand>,
}

impl World {
    fn folder_of(view: ListView) -> i64 {
        match view.scope {
            ListScope::Folder(id) => id.raw(),
            _ => INBOX,
        }
    }

    /// The messages a list holds, in its order.
    fn held(&self, view: ListView) -> Vec<Mail> {
        let mut mail: Vec<Mail> = self
            .mail
            .iter()
            .filter(|mail| {
                mail.folder == Self::folder_of(view)
                    && (view.filter != ListFilter::Unread || !mail.read)
                    && view
                        .focus
                        .is_none_or(|focus| (focus == Classification::Other) == mail.other)
            })
            .cloned()
            .collect();
        mail.sort_by_key(|mail| (mail.back, -mail.id));
        if view.reversed {
            mail.reverse();
        }
        mail
    }

    fn summary(&self, mail: &Mail) -> MessageSummary {
        let mut summary = message(mail.id, self.account.id, mail.back);
        summary.folder = folder_id(mail.folder);
        summary.conversation = Some(talk(mail.talk));
        summary.read = mail.read;
        if mail.here {
            summary.draft = true;
            summary.conversation = None;
            summary.server_id = ServerId::of_draft(draft(mail.id));
        }
        summary
    }

    fn rows(&self, view: ListView) -> Vec<ListRow> {
        let held = self.held(view);
        let number = |count: usize| u32::try_from(count).expect("a count");
        // How many messages a conversation has, and how many of them are unread.
        let mut talks: HashMap<i64, (usize, usize)> = HashMap::new();
        for mail in &held {
            let (all, unread) = talks.entry(mail.talk).or_default();
            *all += 1;
            *unread += usize::from(!mail.read);
        }
        let mut seen = HashSet::new();
        held.iter()
            .filter(|mail| !view.groups_conversations() || seen.insert(mail.talk))
            .map(|mail| {
                // A conversation stands where its newest message does.
                let (all, unread) = talks[&mail.talk];
                let summary = self.summary(mail);
                ListRow {
                    key: RowKey::by_date(&summary),
                    conversation: view.groups_conversations().then(|| ConversationSummary {
                        count: number(all),
                        unread: number(unread),
                        participants: summary.from.clone().into_iter().collect(),
                        flagged: false,
                        has_attachments: false,
                        high_importance: false,
                    }),
                    message: summary,
                }
            })
            .collect()
    }

    fn state(&self, view: ListView) -> ListState {
        let folder = Self::folder_of(view);
        let in_folder = || self.mail.iter().filter(move |mail| mail.folder == folder);
        let number = |count: usize| u32::try_from(count).expect("a count");
        ListState {
            rows: number(self.rows(view).len()),
            messages: number(in_folder().count()),
            unread: number(in_folder().filter(|mail| !mail.read).count()),
            other_unread: view
                .focus
                .map(|_| number(in_folder().filter(|mail| mail.other && !mail.read).count())),
            loading: self.loading,
        }
    }

    /// "The list changed."
    fn told(&self, change: ListChange) -> Option<Event> {
        let (list, view) = self.open?;
        let conversations = match &change {
            ListChange::Everything => Vec::new(),
            ListChange::Messages { added, changed, .. } => self
                .mail
                .iter()
                .filter(|mail| added.iter().chain(changed).any(|id| id.raw() == mail.id))
                .map(key)
                .collect(),
        };
        Some(Event::Mail(MailEvent::ListChanged(ListUpdate {
            list,
            state: self.state(view),
            change,
            conversations,
        })))
    }

    /// The answer to the oldest command.
    fn answer(&mut self) -> Option<Event> {
        let gone = || WindowProblem::ListClosed;
        let broken = || WindowProblem::Storage {
            details: "disk I/O error".to_owned(),
        };
        match self.asked.pop_front()? {
            MailCommand::OpenList { list, view } => {
                self.open = Some((list, view));
                if self.broken {
                    return Some(Event::Mail(MailEvent::ListClosed {
                        list,
                        reason: ListClosed::Storage {
                            details: "disk I/O error".to_owned(),
                        },
                    }));
                }
                self.told(ListChange::Everything)
            }
            MailCommand::RequestWindow {
                list,
                request,
                start,
                limit,
            } => {
                assert!((1..=MAX_WINDOW).contains(&limit), "{limit} rows");
                let result = match self.open {
                    _ if self.broken => Err(broken()),
                    Some((open, view)) if open == list => {
                        let rows = self.rows(view);
                        let range = part(&rows, |row| &row.key, view, &start, limit);
                        Ok(Window {
                            more_before: range.start > 0,
                            more_after: range.end < rows.len(),
                            rows: rows[range].to_vec(),
                        })
                    }
                    _ => Err(gone()),
                };
                Some(Event::Mail(MailEvent::Window(WindowAnswer {
                    list,
                    request,
                    result,
                })))
            }
            MailCommand::RequestConversation {
                list,
                request,
                conversation,
                start,
                limit,
            } => {
                let result = match self.open {
                    _ if self.broken => Err(broken()),
                    Some((open, view)) if open == list => {
                        let rows: Vec<ConversationRow> = self
                            .held(view)
                            .iter()
                            .filter(|mail| key(mail) == conversation)
                            .map(|mail| {
                                let message = self.summary(mail);
                                ConversationRow {
                                    key: RowKey::by_date(&message),
                                    message,
                                    own: false,
                                }
                            })
                            .collect();
                        let range = part(&rows, |row| &row.key, view, &start, limit.min(4));
                        Ok(ConversationWindow {
                            more_before: range.start > 0,
                            more_after: range.end < rows.len(),
                            rows: rows[range].to_vec(),
                        })
                    }
                    _ => Err(gone()),
                };
                Some(Event::Mail(MailEvent::Conversation(ConversationAnswer {
                    list,
                    request,
                    conversation,
                    result,
                })))
            }
            command => panic!("the list does not send {command:?}"),
        }
    }
}

/// Which of `rows` a window from `start` holds. Keys are compared by their place, as the store
/// does: the row a key names may be gone.
fn part<T>(
    rows: &[T],
    key: impl Fn(&T) -> &RowKey,
    view: ListView,
    start: &WindowStart,
    limit: usize,
) -> Range<usize> {
    let place = |key: &RowKey| {
        let text = format!("{key:?}");
        let number = |name: &str| -> i64 {
            let from = text.find(name).expect("a field") + name.len();
            let digits: String = text[from..]
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '-')
                .collect();
            digits.parse().expect("a number")
        };
        let place = (number("received_at: "), number(" id: "));
        // Newest first, or the other way around.
        if view.reversed {
            place
        } else {
            (-place.0, -place.1)
        }
    };
    match start {
        WindowStart::Offset(at) => {
            let at = usize::try_from(*at).expect("an offset").min(rows.len());
            at..rows.len().min(at + limit)
        }
        WindowStart::OffsetFromEnd(rest) => {
            let end = rows
                .len()
                .saturating_sub(usize::try_from(*rest).expect("an offset"));
            end.saturating_sub(limit)..end
        }
        WindowStart::After(from) => {
            let at = rows.partition_point(|row| place(key(row)) <= place(from));
            at..rows.len().min(at + limit)
        }
        WindowStart::Before(from) => {
            let end = rows.partition_point(|row| place(key(row)) < place(from));
            end.saturating_sub(limit)..end
        }
    }
}

fn talk(number: i64) -> ConversationId {
    format!("talk-{number}").parse().expect("an id")
}

fn key(mail: &Mail) -> ConversationKey {
    ConversationKey {
        place: folder_id(mail.folder).into(),
        conversation: talk(mail.talk),
    }
}

fn mail(id: i64, back: i64) -> Mail {
    Mail {
        id,
        folder: INBOX,
        back,
        talk: id,
        read: true,
        other: false,
        here: false,
    }
}

fn ids(ids: &[i64]) -> Vec<MessageId> {
    ids.iter()
        .map(|id| MessageId::from_raw(*id).expect("an id"))
        .collect()
}

fn added(new: &[i64]) -> ListChange {
    ListChange::Messages {
        added: ids(new),
        changed: Vec::new(),
        removed: Vec::new(),
    }
}

fn changed(again: &[i64]) -> ListChange {
    ListChange::Messages {
        added: Vec::new(),
        changed: ids(again),
        removed: Vec::new(),
    }
}

fn removed(gone: &[i64]) -> ListChange {
    ListChange::Messages {
        added: Vec::new(),
        changed: Vec::new(),
        removed: ids(gone),
    }
}

/// The model object, without Qt.
struct Run {
    view: MessagesView,
    world: World,
    rows: Rows<Item>,
    calendar: Calendar,
    said: Vec<String>,
    revealed: Vec<Option<usize>>,
    kept: Vec<bool>,
    closed: Vec<ListScope>,
    /// How many windows were asked for.
    windows: usize,
}

impl Run {
    /// An app with one account, whose Inbox holds `mail`; nothing is open yet.
    fn new(mail: Vec<Mail>, loaded: bool) -> Self {
        let account = account(AccountKind::WorkOrSchool, "alex@example.com");
        let mut run = Self {
            view: MessagesView::new(true),
            world: World {
                account: account.clone(),
                mail,
                open: None,
                loading: !loaded,
                broken: false,
                asked: VecDeque::new(),
            },
            rows: Rows::default(),
            calendar: calendar(NOW),
            said: Vec::new(),
            revealed: Vec::new(),
            kept: Vec::new(),
            closed: Vec::new(),
            windows: 0,
        };
        run.event(&Event::Accounts(vec![account]));
        run.tell_folders(loaded);
        run
    }

    /// The same with the Inbox open and read.
    fn open(mail: Vec<Mail>) -> Self {
        let mut run = Self::new(mail, true);
        run.with(|view, _| view.open(ListScope::Folder(folder_id(INBOX))));
        run.answer_all();
        run
    }

    fn tell_folders(&mut self, loaded: bool) {
        let mut inbox = folder(INBOX, "Inbox", FolderRole::Inbox, 0);
        inbox.loaded = loaded;
        let archive = folder(ARCHIVE, "Archive", FolderRole::Archive, 0);
        let event = tree(&self.world.account, vec![inbox, archive]);
        self.event(&event);
    }

    fn with(&mut self, call: impl FnOnce(&mut MessagesView, &Calendar)) {
        call(&mut self.view, &self.calendar);
        self.after();
    }

    fn event(&mut self, event: &Event) {
        self.with(|view, calendar| view.apply(event, calendar));
    }

    /// What `Messages` does after each call.
    fn after(&mut self) {
        for edit in self.view.take_edits() {
            let before = self.rows.len();
            let signal = self.rows.signal(&edit);
            self.rows.apply(&edit);
            let after = self.rows.len();
            match signal {
                Signal::Inserted { first, count } => {
                    assert!(count > 0 && first <= before && after == before + count);
                }
                Signal::Removed { first, count } => {
                    assert!(count > 0 && first + count <= before && after == before - count);
                }
                Signal::Changed { first, count } => {
                    assert!(count > 0 && first + count <= before && after == before);
                }
            }
        }
        assert!(self.view.same_rows(&self.rows), "the model has the rows");
        assert!(self.view.current().is_none_or(|row| row < self.rows.len()));
        for effect in self.view.take_effects() {
            match effect {
                Effect::Send(command) => {
                    if matches!(command, MailCommand::RequestWindow { .. }) {
                        self.windows += 1;
                    }
                    self.world.asked.push_back(command);
                }
                Effect::KeepConversations(on) => self.kept.push(on),
                Effect::Reveal(row) => self.revealed.push(row),
                Effect::Announce(words) => self.said.push(words),
                Effect::Closed(scope) => self.closed.push(scope),
            }
        }
    }

    fn answer(&mut self) {
        if let Some(event) = self.world.answer() {
            self.event(&event);
        }
    }

    fn answer_all(&mut self) {
        for _ in 0..200 {
            if self.world.asked.is_empty() {
                return;
            }
            self.answer();
        }
        panic!("the list asks without end: {:?}", self.world.asked);
    }

    fn tell(&mut self, change: ListChange) {
        if let Some(event) = self.world.told(change) {
            self.event(&event);
        }
        self.answer_all();
    }

    fn scroll(&mut self, first: usize) {
        self.with(|view, calendar| view.show_rows(first, first + 14, calendar));
        self.answer_all();
    }

    fn expand(&mut self, row: usize, on: bool) {
        self.with(|view, calendar| view.set_expanded(row, on, calendar));
        self.answer_all();
    }

    /// The message shown at `row`.
    fn id(&self, row: usize) -> Option<i64> {
        self.rows.get(row).map(|item| item.message().id.raw())
    }

    fn current(&self) -> Option<i64> {
        self.id(self.view.current()?)
    }

    /// Everything on screen is as the core has it.
    fn check(&self) {
        let Some((_, view)) = self.world.open else {
            return;
        };
        let truth = self.world.rows(view);
        assert_eq!(
            self.rows.tops(),
            truth.len(),
            "as many rows as the list has"
        );
        let mut top = self.rows.before();
        let mut section = None;
        for (at, item) in self.rows.held().iter().enumerate() {
            if item.child() {
                assert!(!item.section_start);
                continue;
            }
            let row = &truth[top];
            assert_eq!(item.message(), &row.message, "row {top}");
            assert_eq!(
                item.shown.count,
                row.conversation.as_ref().map_or(1, |talk| talk.count)
            );
            if top > self.rows.before() {
                assert_eq!(item.section_start, section.as_ref() != Some(&item.section));
            }
            section = Some(item.section.clone());
            top += 1;
            let children = self.rows.children(at);
            if !children.is_empty() {
                let shown: Vec<i64> = children.iter().map(|one| one.message().id.raw()).collect();
                let messages: Vec<i64> = self
                    .world
                    .held(view)
                    .iter()
                    .filter(|mail| RowId::Conversation(key(mail)) == item.id)
                    .map(|mail| mail.id)
                    .collect();
                let more = children.last().map_or(0, |last| last.more);
                assert_eq!(shown.len() + more, messages.len(), "the rest at row {top}");
                assert_eq!(
                    shown,
                    messages[..shown.len()],
                    "the conversation at row {top}"
                );
                assert!(more == 0 || shown.len() == FIRST_SHOWN);
            }
        }
        if !truth.is_empty() {
            let (first, last) = self.view.screen;
            for row in first..=last.min(self.rows.len() - 1) {
                assert!(self.rows.get(row).is_some(), "row {row} on screen is read");
            }
        }
        if let (Some(current), Some(selected)) = (self.view.current(), &self.view.selected)
            && let Some(at) = self.view.at(current)
        {
            assert_eq!(&at, selected, "the selected row is the selected message");
        }
    }
}

/// `count` messages, a minute apart, the newest first and with the largest id.
fn many(count: i64) -> Vec<Mail> {
    (0..count).map(|at| mail(count - at, at * MINUTE)).collect()
}

/// What a click on a notification does: its Inbox opens, then the message.
fn from_a_notification(run: &mut Run, folder: i64, id: i64) {
    run.with(|view, _| view.open(ListScope::Folder(folder_id(folder))));
    run.with(|view, _| view.open_message(ids(&[id])[0]));
}

#[test]
fn a_message_from_a_notification_is_read_at_once_and_selected_when_its_row_comes() {
    let mut run = Run::open((1..=60).map(|id| mail(id, id * MINUTE)).collect());
    let target = |id: i64| Some(ReadingTarget::Message(ids(&[id])[0]));
    // Its list is open: its row is selected and brought on screen.
    run.with(|view, _| view.set_conversations(false));
    run.answer_all();
    from_a_notification(&mut run, INBOX, 5);
    assert_eq!(run.view.current(), Some(4));
    assert_eq!(run.view.reading().target, target(5));
    assert_eq!(run.revealed.last(), Some(&Some(4)));
    // Another list: it is read before the rows are here.
    run.with(|view, _| view.open(ListScope::Folder(folder_id(ARCHIVE))));
    run.answer_all();
    from_a_notification(&mut run, INBOX, 3);
    assert_eq!(run.view.current(), None);
    assert_eq!(run.view.reading().target, target(3));
    run.answer_all();
    assert_eq!(run.view.current(), Some(2));
    assert_eq!(run.view.reading().target, target(3));
    // One that is not in the list (any more) is read all the same, with nothing selected.
    from_a_notification(&mut run, INBOX, 99);
    assert_eq!(run.view.current(), None);
    assert_eq!(run.view.reading().target, target(99));
    run.with(|view, _| view.open(ListScope::Folder(folder_id(ARCHIVE))));
    run.answer_all();
    from_a_notification(&mut run, INBOX, 99);
    run.answer_all();
    assert_eq!(
        (run.view.current(), run.view.reading().target),
        (None, target(99))
    );
    // The user opened something else before the rows came: that counts.
    run.with(|view, _| view.open(ListScope::Folder(folder_id(ARCHIVE))));
    from_a_notification(&mut run, INBOX, 3);
    run.with(|view, _| view.open(ListScope::Folder(folder_id(ARCHIVE))));
    run.answer_all();
    assert_eq!(run.view.reading().target, None);
}

#[test]
fn a_message_from_a_notification_is_read_when_its_list_is_not() {
    let mut run = Run::new(vec![mail(1, MINUTE)], true);
    run.world.broken = true;
    from_a_notification(&mut run, INBOX, 1);
    run.answer_all();
    assert!(run.view.open.as_ref().is_some_and(|open| open.failed));
    let target = Some(ReadingTarget::Message(ids(&[1])[0]));
    assert_eq!(run.view.reading().target, target);
}

#[test]
fn a_folder_opens_with_its_first_rows_and_reads_on_while_scrolling() {
    let mut run = Run::new(many(5_000), true);
    assert_eq!(run.view.face().state, "loading");
    run.with(|view, _| view.open(ListScope::Folder(folder_id(INBOX))));
    assert_eq!(run.view.face().state, "loading");
    run.answer_all();
    let face = run.view.face();
    assert_eq!((face.state, face.title.as_str()), ("rows", "Inbox"));
    assert_eq!(face.account, "Work");
    assert_eq!(face.focus, "focused");
    assert_eq!(face.folder_text, "Inbox · 5000 messages");
    assert_eq!(face.brief_text, "Inbox · 5000 messages");
    assert_eq!(face.counts, "5000 messages");
    assert_eq!(run.rows.len(), 5_000);
    assert_eq!(run.rows.held().len(), FIRST);
    assert_eq!(run.revealed, [None]);
    assert!(
        run.said.is_empty(),
        "opening a folder is not announced here"
    );
    run.check();
    for first in (0..3_000).step_by(12) {
        run.scroll(first);
        run.check();
        assert!(run.rows.held().len() <= 2 * KEPT + 15 + 2 * READ_AHEAD + STEP);
    }
    // Back up, and far away at once.
    for first in (2_000..3_000).rev().step_by(12) {
        run.scroll(first);
        run.check();
    }
    for first in [4_985, 0, 2_500, 100, 4_000] {
        run.scroll(first);
        run.check();
        assert_eq!(run.id(first), Some(5_000 - i64::try_from(first).unwrap()));
    }
}

#[test]
fn a_hundred_thousand_messages_cost_a_few_windows() {
    let mut run = Run::new(Vec::new(), true);
    // Without conversations: the world counts those slowly.
    run.with(|view, _| view.conversations_chosen(false));
    run.world.mail = many(100_000);
    run.with(|view, _| view.open(ListScope::Folder(folder_id(INBOX))));
    run.answer_all();
    assert_eq!(run.rows.len(), 100_000);
    let before = run.windows;
    run.scroll(99_985);
    assert_eq!(run.id(99_999), Some(1));
    run.scroll(50_000);
    assert_eq!(run.id(50_000), Some(50_000));
    assert!(
        run.windows - before <= 4,
        "{} windows",
        run.windows - before
    );
    assert!(run.rows.held().len() < 1_000);
}

#[test]
fn new_mail_comes_in_at_the_top_without_moving_what_is_read() {
    let mut run = Run::open(many(1_000));
    run.with(|view, _| view.select(3));
    assert_eq!(run.current(), Some(997));
    run.world.mail.push(mail(1_001, -MINUTE));
    run.tell(added(&[1_001]));
    run.check();
    assert_eq!(run.id(0), Some(1_001));
    assert_eq!(run.view.current(), Some(4));
    assert_eq!(run.current(), Some(997));
    assert_eq!(run.view.screen.0, 0, "the top stays the top");
    // Scrolled away, the same rows stay on screen.
    run.scroll(500);
    let on_screen = run.id(500);
    run.world.mail.push(mail(1_002, -2 * MINUTE));
    run.world.mail.push(mail(1_003, -3 * MINUTE));
    run.tell(added(&[1_002, 1_003]));
    run.check();
    assert_eq!(run.view.screen.0, 502);
    assert_eq!(run.id(502), on_screen);
    assert_eq!(
        run.view.current(),
        Some(6),
        "selected, though it is not held"
    );
}

#[test]
fn more_changes_than_a_window_holds_are_read_all_the_same() {
    let mut run = Run::open(many(1_000));
    run.scroll(500);
    let new: Vec<i64> = (2_000..5_000).collect();
    for id in &new {
        run.world.mail.push(mail(*id, -*id * MINUTE));
    }
    run.tell(added(&new));
    run.check();
    run.world.mail.truncate(3);
    run.tell(ListChange::Everything);
    run.check();
    assert_eq!(run.rows.len(), 3);
    run.world.mail.clear();
    run.tell(ListChange::Everything);
    let face = run.view.face();
    assert_eq!((face.state, face.empty_kind), ("empty", "inbox"));
}

#[test]
fn answers_that_come_late_are_dropped() {
    let mut mail_here = many(300);
    mail_here.push(Mail {
        folder: ARCHIVE,
        ..mail(400, 0)
    });
    let mut run = Run::open(mail_here);
    // Two folders opened one after the other: the first one's answers mean nothing any more.
    run.with(|view, _| view.open(ListScope::Folder(folder_id(ARCHIVE))));
    run.answer();
    run.with(|view, _| view.open(ListScope::Folder(folder_id(INBOX))));
    assert_eq!(run.rows.len(), 300, "the rows stay until others come");
    run.answer_all();
    run.check();
    assert_eq!(run.rows.len(), 300);
    // A window that a change has overtaken.
    run.with(|view, calendar| view.show_rows(80, 95, calendar));
    let late = run.world.answer().expect("a window");
    run.world.mail.push(mail(301, -MINUTE));
    let told = run.world.told(added(&[301])).expect("an open list");
    run.event(&told);
    run.event(&late);
    run.answer_all();
    run.check();
    assert_eq!(run.rows.len(), 301);
    // For a list that is long gone.
    run.event(&Event::Mail(MailEvent::ListClosed {
        list: ListId(1),
        reason: ListClosed::FolderGone,
    }));
    assert_eq!(run.rows.len(), 301);
}

#[test]
fn filters_and_sorts_say_what_came_of_them() {
    let mut inbox = many(10);
    inbox[1].read = false;
    inbox[4].read = false;
    let mut run = Run::open(inbox);
    run.with(|view, _| view.set_filter("unread"));
    assert_eq!(run.view.face().filter, "unread");
    assert_eq!(
        run.rows.len(),
        10,
        "the old rows stay until the new ones come"
    );
    run.answer_all();
    run.check();
    assert_eq!(run.rows.len(), 2);
    assert_eq!(run.said, ["2 conversations"]);
    assert_eq!(run.view.face().folder_text, "Inbox · 10 messages, 2 unread");
    assert_eq!(run.view.face().brief_text, "Inbox · 2 unread");
    // One is read: it leaves.
    run.world.mail[1].read = true;
    run.tell(changed(&[9]));
    run.check();
    assert_eq!(run.rows.len(), 1);
    run.world.mail[4].read = true;
    run.tell(changed(&[6]));
    let face = run.view.face();
    assert_eq!((face.state, face.empty_kind), ("empty", "filter"));
    assert_eq!(face.empty_title, "No unread messages");
    assert_eq!(face.empty_action, "Show all");
    run.with(|view, _| view.run_empty_action());
    run.answer_all();
    assert_eq!((run.rows.len(), run.view.face().filter), (10, "all"));
    // The rest: by a name that does not exist nothing happens.
    run.with(|view, _| view.set_filter("starred"));
    run.with(|view, _| view.set_focus("everything"));
    run.with(|view, _| view.sort_by("colour"));
    assert!(run.world.asked.is_empty());
    run.with(|view, _| view.set_reversed(true));
    run.answer_all();
    run.check();
    assert_eq!(run.id(0), Some(1));
    assert_eq!(
        run.said.last().map(String::as_str),
        Some("10 conversations")
    );
    run.with(|view, _| view.sort_by("subject"));
    let face = run.view.face();
    assert_eq!((face.sort, face.reversed), ("subject", false));
    assert!(!face.can_group);
    run.answer_all();
    assert_eq!(run.said.last().map(String::as_str), Some("10 messages"));
    assert!(run.rows.get(0).is_some_and(|row| row.section.is_empty()));
    // Another folder: everything again, the sort stays.
    run.with(|view, _| view.set_filter("flagged"));
    run.with(|view, _| view.open(ListScope::Folder(folder_id(ARCHIVE))));
    let face = run.view.face();
    assert_eq!((face.filter, face.sort, face.focus), ("all", "subject", ""));
}

#[test]
fn people_are_whom_the_rows_show() {
    let mut run = Run::open(many(2));
    assert_eq!(run.view.face().people_text, "From");
    for (role, text) in [
        (FolderRole::SentItems, "To"),
        (FolderRole::Drafts, "To"),
        (FolderRole::Archive, "From"),
    ] {
        let folders = vec![
            folder(INBOX, "Inbox", FolderRole::Inbox, 0),
            folder(ARCHIVE, "Other", role, 0),
        ];
        let event = tree(&run.world.account, folders);
        run.event(&event);
        run.with(|view, _| view.open(ListScope::Folder(folder_id(ARCHIVE))));
        assert_eq!(run.view.face().people_text, text, "{role:?}");
        run.with(|view, _| view.open(ListScope::AllInboxes));
        assert_eq!(run.view.face().people_text, "From");
    }
}

#[test]
fn what_is_snoozed_comes_back_soonest_first() {
    let snoozed = |id, back: i64, talk| Mail {
        folder: ARCHIVE,
        talk,
        ..mail(id, back)
    };
    let mut run = Run::new(
        vec![
            snoozed(1, -9 * DAY, 1),
            snoozed(2, -DAY, 2),
            snoozed(3, -60 * MINUTE, 1),
            snoozed(4, -2 * DAY, 4),
        ],
        true,
    );
    let account = run.world.account.clone();
    let folders = vec![
        folder(INBOX, "Inbox", FolderRole::Inbox, 0),
        folder(ARCHIVE, "Snoozed", FolderRole::Regular, 0),
    ];
    let Event::Mail(MailEvent::Folders(mut folders)) = tree(&account, folders) else {
        panic!("not a tree");
    };
    folders.snoozed = Some(folder_id(ARCHIVE));
    run.event(&Event::Mail(MailEvent::Folders(folders)));
    run.with(|view, _| view.open(ListScope::Folder(folder_id(ARCHIVE))));
    run.answer_all();
    let sections = |run: &Run| -> Vec<(Option<i64>, String)> {
        (0..run.rows.len())
            .map(|at| (run.id(at), run.rows.get(at).unwrap().section.clone()))
            .collect()
    };
    let soonest = [
        (Some(3), "Back today".to_owned()),
        (Some(2), "Back tomorrow".to_owned()),
        (Some(4), "Back this week".to_owned()),
        (Some(1), "Back later".to_owned()),
    ];
    assert_eq!(sections(&run), soonest);
    let face = run.view.face();
    assert_eq!(
        (face.order_text, face.reversed_text),
        ("Soonest first", "Latest first")
    );
    assert!(
        !face.reversed && !face.can_group,
        "each comes back by itself"
    );
    assert_eq!(face.counts, "4 messages");
    run.with(|view, _| view.set_reversed(true));
    run.answer_all();
    let mut latest = soonest;
    latest.reverse();
    assert_eq!(sections(&run), latest);
    // By subject it is a list like any other.
    run.with(|view, _| view.sort_by("subject"));
    run.answer_all();
    assert!(sections(&run).iter().all(|(_, section)| section.is_empty()));
    assert_eq!(run.view.face().order_text, "A to Z");
}

#[test]
fn flagged_mail_is_in_the_sections_of_its_days() {
    let calendar = calendar(NOW);
    let mut flagged = message(1, my_mail_core::AccountId::random(), 0);
    assert_eq!(Order::Due.section(&flagged, &calendar), "No date");
    let yesterday = calendar.today().unwrap().plus(-1);
    flagged.flag_dates = Some(my_mail_core::FlagDates::until(yesterday, yesterday));
    assert_eq!(Order::Due.section(&flagged, &calendar), "Overdue");
    let mut run = Run::open(vec![mail(1, 0)]);
    run.with(|view, _| view.open(ListScope::Flagged));
    run.answer_all();
    assert_eq!(run.view.face().order_text, "Soonest first");
    assert_eq!(run.rows.get(0).unwrap().section, "No date");
}

#[test]
fn every_empty_list_has_its_own_words() {
    let mut run = Run::open(Vec::new());
    let words = |run: &Run| {
        let face = run.view.face();
        assert_eq!(face.state, "empty");
        (face.empty_kind, face.empty_title, face.empty_action)
    };
    assert_eq!(
        words(&run),
        ("inbox", "You're all caught up".to_owned(), String::new())
    );
    run.with(|view, _| view.set_filter("to-me"));
    run.answer_all();
    assert_eq!(run.said, ["No messages to you"]);
    for (filter, title) in [
        ("flagged", "No flagged messages"),
        ("has-files", "No messages with files"),
    ] {
        run.with(|view, _| view.set_filter(filter));
        run.answer_all();
        assert_eq!(words(&run).1, title);
    }
    run.with(|view, _| view.open(ListScope::Folder(folder_id(ARCHIVE))));
    run.answer_all();
    assert_eq!(words(&run).1, "Nothing in Archive");
    for (scope, title) in [
        (ListScope::Flagged, "Nothing in Flagged"),
        (ListScope::Drafts, "Nothing in Drafts"),
    ] {
        run.world.loading = false;
        run.with(|view, _| view.open(scope));
        run.answer_all();
        assert_eq!(words(&run).1, title);
        assert_eq!(run.view.face().account, "All accounts");
    }
}

#[test]
fn what_is_under_other_is_one_step_away() {
    let mut inbox = many(3);
    for one in &mut inbox {
        one.other = true;
    }
    inbox[0].read = false;
    let mut run = Run::open(inbox);
    let face = run.view.face();
    assert_eq!(face.empty_kind, "focused");
    assert_eq!(face.empty_title, "Nothing in Focused");
    assert_eq!(face.empty_action, "1 new in Other");
    assert_eq!(face.other_label, "Other · 1");
    run.with(|view, _| view.run_empty_action());
    run.answer_all();
    run.check();
    assert_eq!((run.rows.len(), run.view.face().focus), (3, "other"));
    run.with(|view, _| view.switch_tab());
    run.answer_all();
    run.world.mail[0].read = true;
    run.tell(changed(&[3]));
    assert_eq!(run.view.face().empty_action, "Show Other");
    assert_eq!(run.view.face().other_label, "Other");
    run.world.mail.clear();
    run.with(|view, _| view.switch_tab());
    run.answer_all();
    assert_eq!(run.view.face().empty_title, "Nothing in Other");
}

#[test]
fn the_first_load_shows_rows_as_they_come_and_the_tabs_at_its_end() {
    let mut run = Run::new(Vec::new(), false);
    run.with(|view, _| view.open(ListScope::Folder(folder_id(INBOX))));
    run.answer_all();
    let face = run.view.face();
    assert_eq!((face.state, face.focus), ("loading", ""));
    run.world.mail = many(400);
    run.world.mail[7].other = true;
    let new: Vec<i64> = (1..=400).collect();
    run.tell(added(&new));
    run.check();
    assert_eq!(run.view.face().state, "rows");
    run.scroll(200);
    run.with(|view, _| view.select(205));
    let selected = run.current();
    run.world.loading = false;
    run.tell_folders(true);
    run.answer_all();
    run.check();
    assert_eq!(run.view.face().focus, "focused");
    assert_eq!(run.rows.len(), 399);
    assert_eq!(run.current(), selected);
    assert_eq!(run.view.screen.0, 199, "the same rows are on screen");
}

/// The switch of Settings, and an account whose server sorts nothing.
#[test]
fn the_tabs_are_there_only_while_the_mail_is_sorted() {
    let mut mail = many(6);
    mail[1].other = true;
    let mut run = Run::open(mail);
    let sorts = |run: &mut Run, sorts: bool| {
        let inbox = folder(INBOX, "Inbox", FolderRole::Inbox, 0);
        let Event::Mail(MailEvent::Folders(mut told)) = tree(&run.world.account, vec![inbox])
        else {
            unreachable!("a tree");
        };
        told.sorts_focused = sorts;
        run.event(&Event::Mail(MailEvent::Folders(told)));
        run.answer_all();
        run.check();
    };
    for scope in [ListScope::Folder(folder_id(INBOX)), ListScope::AllInboxes] {
        sorts(&mut run, true);
        run.with(|view, _| view.open(scope));
        run.answer_all();
        assert_eq!((run.view.face().focus, run.rows.len()), ("focused", 5));
        // Switched off while it is open: all of it is one list.
        sorts(&mut run, false);
        assert_eq!((run.view.face().focus, run.rows.len()), ("", 6));
        // Opened anew too.
        run.with(|view, _| view.open(scope));
        run.answer_all();
        assert_eq!(run.view.face().focus, "");
        sorts(&mut run, true);
        assert_eq!((run.view.face().focus, run.rows.len()), ("focused", 5));
    }
}

/// Three messages of one conversation among others: rows 1 (newest of it) and later.
fn talking() -> Vec<Mail> {
    let mut inbox = many(20);
    for at in [1, 5, 9] {
        inbox[at].talk = 100;
    }
    inbox
}

#[test]
fn a_conversation_opens_under_its_row() {
    let mut run = Run::open(talking());
    assert_eq!(run.rows.len(), 18);
    run.expand(1, true);
    run.check();
    assert_eq!(run.rows.len(), 21);
    assert!(run.rows.open(1));
    let under: Vec<Option<i64>> = (2..5).map(|row| run.id(row)).collect();
    assert_eq!(under, [Some(19), Some(15), Some(11)]);
    assert_eq!(run.view.conversation_row(3), 1);
    assert_eq!(run.view.conversation_row(1), 1);
    assert_eq!(run.view.conversation_row(6), 6);
    // A message in it, then closed: the conversation is selected.
    run.with(|view, _| view.select(4));
    assert_eq!(run.current(), Some(11));
    run.expand(1, false);
    run.check();
    assert_eq!((run.rows.len(), run.view.current()), (18, Some(1)));
    // One message is no conversation, and neither is a message in one.
    run.expand(0, true);
    assert_eq!(run.rows.len(), 18);
    run.expand(1, true);
    run.expand(2, true);
    assert_eq!(run.rows.len(), 21);
}

#[test]
fn an_open_conversation_follows_its_messages() {
    let mut run = Run::open(talking());
    run.expand(1, true);
    run.with(|view, _| view.select(3));
    assert_eq!(run.current(), Some(15));
    // An answer comes: the conversation is the first row now, with four messages.
    let mut new = mail(21, -MINUTE);
    new.talk = 100;
    run.world.mail.push(new);
    run.tell(added(&[21]));
    run.check();
    assert!(run.rows.open(0));
    assert_eq!(run.rows.children(0).len(), 4);
    // The selected message goes: the conversation is selected.
    run.world.mail.retain(|mail| mail.id != 15);
    run.tell(removed(&[15]));
    run.check();
    assert_eq!(run.rows.children(0).len(), 3);
    assert_eq!(run.view.current(), Some(0));
    // A message in it is read.
    let one = run
        .world
        .mail
        .iter_mut()
        .find(|mail| mail.id == 11)
        .unwrap();
    one.read = false;
    run.tell(changed(&[11]));
    run.check();
    // It becomes one message.
    run.world
        .mail
        .retain(|mail| mail.talk != 100 || mail.id == 21);
    run.tell(removed(&[19, 11]));
    run.check();
    assert!(!run.rows.open(0));
    // More than a window of it holds is read on.
    for id in 30..45 {
        let mut one = mail(id, id * MINUTE);
        one.talk = 100;
        run.world.mail.push(one);
    }
    run.tell(ListChange::Everything);
    run.expand(0, true);
    run.check();
    assert_eq!(run.rows.children(0).len(), 5);
    run.with(|view, calendar| view.unfold(1, calendar));
    run.check();
    assert_eq!(run.rows.children(0).len(), 16);
}

/// `count` messages of one conversation, the newest of them the first row.
fn long(count: i64) -> Run {
    let mut inbox = many(20);
    inbox[0].talk = 100;
    for id in 1..count {
        let mut one = mail(100 + id, 100_000 + id * MINUTE);
        one.talk = 100;
        inbox.push(one);
    }
    Run::open(inbox)
}

#[test]
fn a_long_conversation_opens_with_its_first_five() {
    let mut run = long(9);
    run.expand(0, true);
    assert_eq!(run.rows.children(0).len(), 9, "nine are not long");

    let mut run = long(34);
    run.expand(0, true);
    run.check();
    assert_eq!(run.rows.children(0).len(), 5);
    let more = |run: &Run| {
        run.rows
            .children(0)
            .iter()
            .map(|row| row.more)
            .collect::<Vec<_>>()
    };
    assert_eq!(more(&run), [0, 0, 0, 0, 29]);
    // One of those that are not shown is read elsewhere, and one more comes.
    run.world
        .mail
        .iter_mut()
        .find(|mail| mail.id == 133)
        .unwrap()
        .read ^= true;
    let mut new = mail(200, -MINUTE);
    new.talk = 100;
    run.world.mail.push(new);
    run.tell(ListChange::Messages {
        added: ids(&[200]),
        changed: ids(&[133]),
        removed: Vec::new(),
    });
    run.check();
    assert_eq!(more(&run), [0, 0, 0, 0, 30]);
    // The message that the keys are on stays selected while the rest is brought.
    run.with(|view, _| view.select(5));
    let on = run.current();
    run.with(|view, calendar| view.unfold(5, calendar));
    run.answer_all();
    run.check();
    assert_eq!(run.rows.children(0).len(), 35);
    assert!(more(&run).iter().all(|more| *more == 0));
    assert_eq!(run.current(), on);
    // It stays whole when it grows, and folds again once it was closed.
    let mut new = mail(201, -2 * MINUTE);
    new.talk = 100;
    run.world.mail.push(new);
    run.tell(added(&[201]));
    run.check();
    assert_eq!(run.rows.children(0).len(), 36);
    run.expand(0, false);
    run.expand(0, true);
    assert_eq!(run.rows.children(0).len(), 5);
    // There is nothing to bring for a row that is in no folded conversation, or for none.
    let rows = run.rows.len();
    run.with(|view, calendar| {
        view.unfold(8, calendar);
        view.unfold(10_000, calendar);
    });
    assert_eq!(run.rows.len(), rows);
}

#[test]
fn a_conversation_that_grows_long_while_it_is_open_is_not_folded() {
    let mut run = long(9);
    run.expand(0, true);
    let mut new = mail(200, -MINUTE);
    new.talk = 100;
    run.world.mail.push(new);
    run.tell(added(&[200]));
    run.check();
    assert_eq!(run.rows.children(0).len(), 10);
}

#[test]
fn a_conversation_scrolled_far_away_opens_again_when_it_comes_back() {
    let mut inbox = many(3_000);
    inbox[1].talk = 9_999;
    inbox[5].talk = 9_999;
    let mut run = Run::open(inbox);
    run.expand(1, true);
    assert_eq!(run.rows.len(), 3_001);
    run.scroll(2_500);
    run.check();
    assert_eq!(run.rows.len(), 2_999);
    run.scroll(0);
    run.check();
    assert!(run.rows.open(1));
}

#[test]
fn the_selection_moves_to_the_next_row_when_its_message_goes() {
    let mut run = Run::open(many(10));
    run.with(|view, _| view.select(4));
    run.world.mail.retain(|mail| mail.id != 6);
    run.tell(removed(&[6]));
    run.check();
    assert_eq!((run.view.current(), run.current()), (Some(4), Some(5)));
    // The last row: the one before.
    run.with(|view, _| view.select(8));
    run.world.mail.retain(|mail| mail.id != 1);
    run.tell(removed(&[1]));
    assert_eq!((run.view.current(), run.current()), (Some(7), Some(2)));
    run.with(|view, _| view.step(1));
    assert_eq!(run.view.current(), Some(7), "there is no next one");
    run.with(|view, _| view.step(-1));
    assert_eq!(run.revealed.last(), Some(&Some(6)));
    run.with(|view, _| view.select(99));
    assert_eq!(run.view.current(), Some(6));
    run.world.mail.clear();
    run.tell(ListChange::Everything);
    assert_eq!(run.view.current(), None);
    run.with(|view, _| view.step(1));
    assert_eq!(run.view.current(), None);
}

fn draft(id: i64) -> DraftId {
    DraftId::from_raw(id).expect("an id")
}

/// Ten messages, of which these are drafts that only this computer has.
fn with_drafts(here: &[i64]) -> Run {
    let mut mail = many(10);
    for one in &mut mail {
        one.here = here.contains(&one.id);
    }
    Run::open(mail)
}

#[test]
fn a_draft_of_this_computer_is_opened_and_never_read() {
    let mut run = with_drafts(&[8]);
    assert!(run.rows.get(2).is_some_and(|row| row.shown.here));
    assert_eq!(run.view.draft_at(2), Some(RowDraft::Here(draft(8))));
    assert_eq!(run.view.draft_here_at(2), Some(draft(8)));
    assert_eq!(
        (run.view.draft_at(1), run.view.draft_here_at(1)),
        (None, None)
    );
    run.with(|view, _| view.select(1));
    let ahead = run.view.reading().ahead;
    assert!(!ahead.contains(&ids(&[8])[0]), "nothing of it is fetched");
    run.with(|view, _| view.step(1));
    assert_eq!(run.current(), Some(8));
    assert_eq!(run.view.reading(), reading_view::Selection::default());
    let choice = run.view.choice();
    assert!(choice.selection.is_some());
    assert_eq!(choice.known.messages, 0);
    assert_eq!(choice.known.drafts_here, [draft(8)]);
    let (_, marks) = run.view.row_marks();
    assert!(marks[2].here && !marks[1].here);
}

#[test]
fn a_draft_the_server_has_now_stays_the_selected_row() {
    let mut run = with_drafts(&[8, 5]);
    run.with(|view, _| view.select(2));
    let revealed = run.revealed.len();
    run.world
        .mail
        .iter_mut()
        .for_each(|mail| mail.here &= mail.id != 8);
    run.tell(changed(&[8]));
    assert_eq!(run.view.current(), Some(2));
    assert_eq!(run.current(), Some(8));
    assert_eq!(run.revealed.len(), revealed, "nothing moves");
    assert!(run.rows.get(2).is_some_and(|row| !row.shown.here));
    assert!(matches!(
        run.view.reading().target,
        Some(ReadingTarget::Conversation(_))
    ));
    assert_eq!(run.view.choice().known.messages, 1);
    // One of several selected stays selected, and a range starts at it.
    run.with(|view, _| view.toggle(5));
    assert_eq!(run.view.choice().known.drafts_here, [draft(5)]);
    run.world.mail.iter_mut().for_each(|mail| mail.here = false);
    run.tell(changed(&[5]));
    assert_eq!(acted_on(&run), ids(&[5, 8]));
    run.with(|view, _| view.extend_to(6));
    run.answer_all();
    assert_eq!(acted_on(&run), ids(&[4, 5]));
}

#[test]
fn nothing_opens_by_itself_after_a_draft_of_this_computer() {
    // It goes elsewhere: the next row is selected, and stays unread whatever changes then.
    let mut run = with_drafts(&[8]);
    run.with(|view, _| view.select(2));
    run.world.mail.retain(|mail| mail.id != 8);
    run.tell(removed(&[8]));
    assert_eq!(run.current(), Some(7));
    run.tell(changed(&[7]));
    assert_eq!(run.view.reading().target, None);
    // Nor what the keys stand on while several are being selected.
    let mut run = with_drafts(&[8]);
    run.with(|view, _| view.select(2));
    run.with(|view, _| view.extend_to(3));
    run.world.mail.iter_mut().for_each(|mail| mail.here = false);
    run.tell(changed(&[8]));
    assert_eq!(run.view.reading().target, None);
    // Deleted here, the setting says what opens.
    let mut run = with_drafts(&[8]);
    run.with(|view, _| view.select(2));
    run.with(|view, _| view.taken_out(AfterRemoving::Next));
    run.world.mail.retain(|mail| mail.id != 8);
    run.tell(removed(&[8]));
    assert!(run.view.reading().target.is_some());
}

/// It was marked as read just before it was archived, and both come with the same rows.
#[test]
fn archiving_what_changed_a_moment_ago_goes_on_to_the_next() {
    for (after, then) in [
        (AfterRemoving::Next, Some(8)),
        (AfterRemoving::Previous, Some(10)),
        (AfterRemoving::Nothing, None),
    ] {
        let mut run = Run::open(many(10));
        run.with(|view, _| view.select(1));
        let event = run.world.told(changed(&[9])).unwrap();
        run.event(&event);
        run.with(|view, _| view.taken_out(after));
        run.world.mail.retain(|mail| mail.id != 9);
        let event = run.world.told(removed(&[9])).unwrap();
        run.event(&event);
        run.answer_all();
        assert_eq!(run.current(), then, "{after:?}");
        assert_eq!(run.view.reading().target.is_some(), then.is_some());
    }
}

#[test]
fn drafts_of_this_computer_are_counted_apart() {
    let mut run = with_drafts(&[8, 5]);
    run.with(|view, _| view.select(1));
    run.with(|view, _| view.toggle(2));
    let known = run.view.choice().known;
    assert_eq!((known.messages, known.drafts_here), (1, vec![draft(8)]));
    run.with(|view, _| view.select_all());
    let known = run.view.choice().known;
    assert_eq!(known.messages, 8);
    assert_eq!(known.drafts_here, [draft(8), draft(5)]);
}

/// The rows a command would act on.
fn acted_on(run: &Run) -> Vec<MessageId> {
    match run.view.choice().selection {
        Some(my_mail_core::Selection::Rows { rows, .. }) => {
            let mut rows = rows;
            rows.sort_unstable();
            rows
        }
        other => panic!("not rows: {other:?}"),
    }
}

#[test]
fn a_range_holds_the_rows_that_were_never_read() {
    let mut run = Run::open(many(2_000));
    run.with(|view, _| view.set_conversations(false));
    run.answer_all();
    run.with(|view, _| view.select(1));
    run.scroll(1_500);
    run.with(|view, _| view.extend_to(1_500));
    assert_eq!(run.view.choice().selection, None, "not before it is whole");
    run.answer_all();
    let chosen = acted_on(&run);
    assert_eq!(chosen.len(), 1_500);
    assert_eq!(chosen.last(), MessageId::from_raw(1_999).as_ref());
    assert_eq!(
        run.view.reading().target,
        Some(reads(1_999)),
        "still what was read"
    );
    // Back up past the first: the other side of it, and nothing of the old one.
    run.scroll(0);
    run.with(|view, _| view.extend_to(0));
    run.answer_all();
    assert_eq!(acted_on(&run), ids(&[1_999, 2_000]));
}

#[test]
fn rows_are_taken_and_left_one_by_one_and_all_at_once() {
    let mut run = Run::open(many(10));
    run.with(|view, _| view.set_conversations(false));
    run.answer_all();
    run.with(|view, _| view.select(0));
    run.with(|view, _| view.toggle(3));
    run.with(|view, _| view.toggle(5));
    assert_eq!(acted_on(&run), ids(&[5, 7, 10]));
    run.with(|view, _| view.toggle(3));
    assert!(run.view.chosen(5) && !run.view.chosen(3));
    // One of them goes.
    run.world.mail.retain(|mail| mail.id != 5);
    run.tell(removed(&[5]));
    assert_eq!(acted_on(&run), ids(&[10]));

    run.with(|view, _| view.select_all());
    let all = run.view.choice();
    assert!(all.everything && all.selecting);
    assert_eq!((all.known.messages, all.total), (9, Some(9)));
    assert!(matches!(
        all.selection,
        Some(my_mail_core::Selection::AllBut { .. })
    ));
    run.with(|view, _| view.toggle(2));
    assert!(!run.view.choice().everything);
    // Archived: the setting says what is selected afterwards, and nothing is any more.
    run.with(|view, _| view.taken_out(AfterRemoving::default()));
    assert!(!run.view.choice().selecting);
}

#[test]
fn a_list_that_is_gone_holds_nothing_that_was_selected() {
    let mut run = Run::open(many(10));
    run.with(|view, _| view.toggle(1));
    assert!(run.view.choice().selecting);
    run.with(|view, _| view.open(ListScope::Folder(folder_id(ARCHIVE))));
    assert!(!run.view.choice().selecting);
    run.answer_all();
    run.with(|view, _| view.open(ListScope::Folder(folder_id(INBOX))));
    run.answer();
    run.with(|view, _| view.set_selecting(true));
    run.world.broken = true;
    run.answer_all();
    assert_eq!(run.view.face().empty_action, "Try again");
    assert!(!run.view.choice().selecting);
}

fn reads(id: i64) -> ReadingTarget {
    ReadingTarget::Message(MessageId::from_raw(id).expect("an id"))
}

#[test]
fn what_is_read_is_what_the_user_selected() {
    let mut run = Run::open(many(10));
    assert_eq!(
        run.view.reading(),
        reading_view::Selection::default(),
        "nothing yet"
    );
    run.with(|view, _| view.set_conversations(false));
    run.answer_all();
    run.with(|view, _| view.select(2));
    let reading = run.view.reading();
    assert_eq!(reading.target, Some(reads(8)));
    assert_eq!(reading.ahead, ids(&[7, 6, 5, 4, 3]));
    // It is moved or deleted elsewhere: the next row is selected, and not opened by itself.
    run.world.mail.retain(|mail| mail.id != 8);
    run.tell(removed(&[8]));
    assert_eq!(run.current(), Some(7));
    assert_eq!(run.view.reading().target, Some(reads(8)));
    run.with(|view, _| view.step(1));
    assert_eq!(run.view.reading().target, Some(reads(6)));
    // The end of the list has little after it.
    run.with(|view, _| view.select(7));
    assert_eq!(run.view.reading().ahead, ids(&[1]));
    run.with(|view, _| view.select(8));
    assert_eq!(run.view.reading().ahead, ids(&[]));
    // Another folder has nothing selected.
    run.with(|view, _| view.open(ListScope::Folder(folder_id(ARCHIVE))));
    assert_eq!(run.view.reading(), reading_view::Selection::default());
}

#[test]
fn a_conversation_is_read_whole_and_a_message_in_it_alone() {
    let mut run = Run::open(talking());
    run.expand(1, true);
    run.with(|view, _| view.select(1));
    let conversation = Some(ReadingTarget::Conversation(key(&run.world.mail[1])));
    let reading = run.view.reading();
    assert_eq!(reading.target, conversation);
    // Its own messages come with it: ahead are the rows after it, without those it already has.
    assert_eq!(reading.ahead, ids(&[18, 17, 16, 14, 13]));
    run.with(|view, _| view.select(3));
    assert_eq!(run.view.reading().target, Some(reads(15)));
    // Folded, its row is selected, but nobody chose to read it.
    run.expand(1, false);
    assert_eq!(run.view.current(), Some(1));
    assert_eq!(run.view.reading().target, Some(reads(15)));
    // A single message is a conversation of one: an answer to it does not make it something else.
    run.with(|view, _| view.select(0));
    assert_eq!(
        run.view.reading().target,
        Some(ReadingTarget::Conversation(key(&run.world.mail[0])))
    );
}

#[test]
fn a_place_that_is_not_read_yet_opens_when_its_row_comes() {
    let mut run = Run::open(many(5_000));
    run.with(|view, _| view.select(0));
    let first = run.view.reading().target;
    run.with(|view, _| view.select(4_999));
    assert_eq!(run.view.reading().target, None, "not the one before");
    run.scroll(4_985);
    let last = run.view.reading().target;
    assert!(last.is_some() && last != first);
}

#[test]
fn a_jump_past_what_is_read_selects_the_place_until_its_row_comes() {
    let mut run = Run::open(many(5_000));
    run.with(|view, _| view.select(4_999));
    assert_eq!(run.view.current(), Some(4_999));
    run.scroll(4_985);
    run.check();
    assert_eq!(run.current(), Some(1));
    run.world.mail.push(mail(5_001, -MINUTE));
    run.tell(added(&[5_001]));
    assert_eq!((run.view.current(), run.current()), (Some(5_000), Some(1)));
}

#[test]
fn conversations_or_messages_is_the_users_choice() {
    let mut run = Run::open(talking());
    run.with(|view, _| view.set_conversations(false));
    run.answer_all();
    run.check();
    assert_eq!(run.kept, [false]);
    assert_eq!(run.rows.len(), 20);
    assert!(!run.view.face().conversations);
    // The setting says the same: nothing more happens.
    run.with(|view, _| view.conversations_chosen(false));
    run.with(|view, _| view.set_conversations(false));
    assert!(run.world.asked.is_empty());
    assert_eq!(run.kept, [false]);
    run.with(|view, _| view.conversations_chosen(true));
    run.answer_all();
    assert_eq!((run.rows.len(), run.kept.len()), (18, 1));
}

#[test]
fn a_list_that_cannot_be_read_says_so_and_can_be_tried_again() {
    let mut run = Run::new(many(300), true);
    run.world.broken = true;
    run.with(|view, _| view.open(ListScope::Folder(folder_id(INBOX))));
    run.answer_all();
    let face = run.view.face();
    assert_eq!(face.empty_title, "Couldn't show Inbox");
    assert_eq!(face.empty_action, "Try again");
    run.world.broken = false;
    run.with(|view, _| view.run_empty_action());
    run.answer_all();
    run.check();
    assert_eq!(run.view.face().state, "rows");
    // It breaks while scrolling: what is there stays, and it is not asked for over and over.
    run.expand(1, true);
    run.world.broken = true;
    let before = run.windows;
    run.scroll(90);
    assert_eq!(run.view.face().state, "rows");
    assert_eq!(run.windows, before + 1);
    run.world.broken = false;
    run.scroll(91);
    run.check();
    // The first window of a list fails after it opened.
    run.with(|view, _| view.set_filter("unread"));
    run.with(|view, _| view.set_filter("all"));
    run.answer();
    run.answer();
    run.world.broken = true;
    run.answer_all();
    assert_eq!(run.view.face().empty_action, "Try again");
}

#[test]
fn a_conversation_that_cannot_be_read_stays_closed() {
    let mut run = Run::open(talking());
    run.world.broken = true;
    run.expand(1, true);
    assert_eq!(run.rows.len(), 18);
    run.world.broken = false;
    run.expand(1, true);
    assert_eq!(run.rows.len(), 21);
}

#[test]
fn a_folder_that_is_gone_is_told_and_the_last_account_takes_the_list_along() {
    let mut run = Run::open(many(5));
    let inbox = ListScope::Folder(folder_id(INBOX));
    let (list, _) = run.world.open.expect("an open list");
    run.event(&Event::Mail(MailEvent::ListClosed {
        list,
        reason: ListClosed::FolderGone,
    }));
    assert_eq!(run.closed, [inbox]);
    assert_eq!((run.rows.len(), run.view.face().state), (0, "loading"));
    run.with(|view, _| view.open(inbox));
    run.answer_all();
    assert_eq!(run.rows.len(), 5);
    // Opening it again changes nothing.
    run.with(|view, _| view.open(inbox));
    assert!(run.world.asked.is_empty());
    run.event(&Event::Accounts(Vec::new()));
    assert_eq!(run.rows.len(), 0);
    // Nothing to do anything with.
    run.with(|view, _| view.set_filter("unread"));
    run.with(|view, _| view.run_empty_action());
    run.with(|view, calendar| view.show_rows(0, 4, calendar));
    assert!(run.world.asked.is_empty());
}

#[test]
fn an_account_that_needs_sign_in_is_named_over_its_rows() {
    let mut run = Run::open(many(5));
    let account = run.world.account.clone();
    run.event(&sync(&account, activity(Activity::NeedsSignIn)));
    let face = run.view.face();
    assert_eq!(face.sign_in_text, "Sign in again to keep Work up to date.");
    assert_eq!(face.sign_in_account, account.id.to_string());
    assert_eq!(face.state, "rows");
    run.event(&sync(&account, activity(Activity::UpToDate)));
    assert_eq!(run.view.face().sign_in_text, "");
    run.event(&favourites(Vec::new()));
}

#[test]
fn a_server_that_leads_into_this_network_is_told_over_the_rows() {
    let mut run = Run::open(many(5));
    let told = || {
        activity(Activity::Problem {
            kind: ProblemKind::PrivateServer,
            details: String::new(),
            retry_at: None,
        })
    };
    let rest = "into the network you are in. my-mail tries again by itself. No password was sent.";
    for (server, begin, can_change) in [
        ("mail.example.org", "mail.example.org now leads", true),
        // It is on the internet: somebody else answers here, and there is nothing to allow.
        ("imap.fastmail.com", "Fastmail's server leads", false),
    ] {
        let account = AccountSummary {
            server: Some(server.to_owned()),
            ..run.world.account.clone()
        };
        run.event(&Event::Accounts(vec![account.clone()]));
        run.event(&sync(&account, told()));
        let face = run.view.face();
        assert_eq!(face.sign_in_text, format!("{begin} {rest}"));
        assert_eq!(face.sign_in_account, "");
        let id = if can_change {
            account.id.to_string()
        } else {
            String::new()
        };
        assert_eq!(face.servers_account, id);
        run.event(&sync(&account, activity(Activity::UpToDate)));
        assert_eq!(run.view.face().sign_in_text, "");
    }
}

#[test]
fn another_day_writes_the_sections_again() {
    let mut run = Run::open(vec![mail(3, MINUTE), mail(2, DAY), mail(1, 60 * DAY)]);
    let sections = |run: &Run| -> Vec<(String, bool)> {
        run.rows
            .held()
            .iter()
            .map(|row| (row.section.clone(), row.section_start))
            .collect()
    };
    let today = sections(&run);
    assert_eq!(today[0], ("Today".to_owned(), true));
    assert_eq!(today[1], ("Yesterday".to_owned(), true));
    run.calendar = calendar(NOW + DAY);
    run.with(MessagesView::tick);
    assert_eq!(sections(&run)[0], ("Yesterday".to_owned(), true));
    assert_eq!(run.rows.len(), 3);
}

/// Something that happens to a list.
#[derive(Debug, Clone)]
enum Happening {
    Arrives {
        back: i64,
        talk: i64,
        other: bool,
    },
    Goes(usize),
    IsRead(usize),
    /// The core tells what happened since the last time.
    Told,
    Answered,
    Scrolled(usize),
    Selected(usize),
    Stepped(isize),
    Expanded(usize, bool),
    Unfolded(usize),
    Filtered(bool),
    Switched,
    Reversed(bool),
    Grouped(bool),
}

fn happening() -> impl Strategy<Value = Happening> {
    use Happening::*;
    prop_oneof![
        4 => (-50..700_i64, 0..60_i64, any::<bool>()).prop_map(|(back, talk, other)| Arrives {
            back: back * MINUTE,
            talk,
            other,
        }),
        3 => any::<usize>().prop_map(Goes),
        2 => any::<usize>().prop_map(IsRead),
        5 => Just(Told),
        8 => Just(Answered),
        5 => any::<usize>().prop_map(Scrolled),
        2 => any::<usize>().prop_map(Selected),
        2 => (-2..=2_isize).prop_map(Stepped),
        4 => (any::<usize>(), any::<bool>()).prop_map(|(row, on)| Expanded(row, on)),
        2 => any::<usize>().prop_map(Unfolded),
        1 => any::<bool>().prop_map(Filtered),
        1 => Just(Switched),
        1 => any::<bool>().prop_map(Reversed),
        1 => any::<bool>().prop_map(Grouped),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(192))]

    /// Whatever happens in whatever order, once everything is told and answered the list shows
    /// what the core has, with the same message selected; Qt is told right all the way.
    #[test]
    fn the_list_ends_up_as_the_core_has_it(
        count in 0..700_i64,
        happenings in proptest::collection::vec(happening(), 1..60),
    ) {
        let mut inbox = many(count);
        for (at, one) in inbox.iter_mut().enumerate() {
            one.talk = if at % 3 == 0 { i64::try_from(at % 60).unwrap() } else { 1_000 + one.id };
            one.read = at % 4 != 0;
            one.other = at % 5 == 0;
        }
        let mut run = Run::open(inbox);
        let mut next = 10_000;
        let (mut came, mut again, mut went) = (Vec::new(), Vec::new(), Vec::new());
        for happening in happenings.into_iter().chain([Happening::Told]) {
            let rows = run.rows.len();
            let messages = run.world.mail.len();
            match happening {
                Happening::Arrives { back, talk, other } => {
                    next += 1;
                    run.world.mail.push(Mail { talk, other, read: false, ..mail(next, back) });
                    came.push(next);
                }
                Happening::Goes(at) if messages > 0 => {
                    went.push(run.world.mail.remove(at % messages).id);
                }
                Happening::IsRead(at) if messages > 0 => {
                    let one = &mut run.world.mail[at % messages];
                    one.read = !one.read;
                    again.push(one.id);
                }
                Happening::Told => {
                    let change = ListChange::Messages {
                        added: ids(&std::mem::take(&mut came)),
                        changed: ids(&std::mem::take(&mut again)),
                        removed: ids(&std::mem::take(&mut went)),
                    };
                    if let Some(event) = run.world.told(change) {
                        run.event(&event);
                    }
                }
                Happening::Answered => run.answer(),
                Happening::Scrolled(at) if rows > 0 => {
                    let first = at % rows;
                    run.with(|view, calendar| view.show_rows(first, first + 14, calendar));
                }
                Happening::Selected(at) if rows > 0 => run.with(|view, _| view.select(at % rows)),
                Happening::Stepped(step) => run.with(|view, _| view.step(step)),
                Happening::Expanded(at, on) if rows > 0 => {
                    run.with(|view, calendar| view.set_expanded(at % rows, on, calendar));
                }
                Happening::Unfolded(at) if rows > 0 => {
                    run.with(|view, calendar| view.unfold(at % rows, calendar));
                }
                Happening::Filtered(on) => {
                    run.with(|view, _| view.set_filter(if on { "unread" } else { "all" }));
                }
                Happening::Switched => run.with(|view, _| view.switch_tab()),
                Happening::Reversed(on) => run.with(|view, _| view.set_reversed(on)),
                Happening::Grouped(on) => run.with(|view, _| view.set_conversations(on)),
                _ => {}
            }
        }
        run.answer_all();
        run.check();
    }
}
