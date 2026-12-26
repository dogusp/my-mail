//! What `Search` shows and asks (DESIGN §3.16, ARCHITECTURE §9.10): the results of the one search there
//! is, as a window onto what was found, and the filters that are read from its text. Plain Rust, tested
//! without Qt.
//!
//! What was typed counts at once, for the filters and for what is asked of the core; the rows, their
//! number and the words around them are those of the results shown last, until the next are there. An
//! answer to an older text is dropped.

use std::collections::HashMap;
use std::rc::Rc;

use my_mail_core::writing::DraftId;
use my_mail_core::{
    AccountId, Activity, BodyState, Choices, ChoicesOf, DateOrder, DateRange, Day, Event,
    FilterValue, FlagStatus, FolderRole, FoundPerson, Importance, ListScope, MAX_AHEAD, MAX_ROWS,
    MailEvent, Mailbox, MessageId, Problem, ProblemReason, ReadMessage, ReadingTarget, ResultKey,
    ResultRow, SearchCommand, SearchEvent, SearchField, SearchFilter, SearchId, SearchMarks,
    SearchOrder, SearchRequest, SearchResults, SelectionFacts, ServerMessage, ServerSearch,
    Snippet, address_key, clear_filter, filters_set, mail_from, searches_for_anything, set_filter,
    utf16_marks,
};

use super::list_rows::{Edit, End, Planned, Row, Rows};
use super::mail_data::{MailData, inside};
use super::message_text::{self, Shown};
use super::messages_view::{RowFacts, facts_of};
use super::reading_room::Room;
use super::reading_view::{Fetching, Notice, Selection};
use super::when::Calendar;

/// How many rows are read beyond each end of what is on screen.
const MARGIN: u32 = 60;
/// How many rows short of the end of what is held the next are asked for.
const NEAR: u32 = 20;
/// How many rows are asked for with the search, before anything is on screen.
const FIRST: u32 = 80;

/// The choices of "Date" (the view adds "Between two dates…").
const RANGES: [(&str, DateRange); 4] = [
    ("Today", DateRange::Today),
    ("Last 7 days", DateRange::Last7Days),
    ("Last 30 days", DateRange::Last30Days),
    ("This year", DateRange::ThisYear),
];

/// What a filter is called in QML, and its name while it is not set.
const fn filter_words(filter: SearchFilter) -> (&'static str, &'static str) {
    match filter {
        SearchFilter::From => ("from", "From"),
        SearchFilter::Date => ("date", "Date"),
        SearchFilter::Folder => ("folder", "Folder"),
        SearchFilter::Unread => ("unread", "Unread"),
        SearchFilter::Flagged => ("flagged", "Flagged"),
        SearchFilter::Files => ("files", "Has files"),
    }
}

fn filter_named(id: &str) -> Option<SearchFilter> {
    SearchFilter::ALL
        .into_iter()
        .find(|filter| filter_words(*filter).0 == id)
}

/// The filters' ids, in the order they stand in.
pub(crate) fn filter_ids() -> [&'static str; 6] {
    SearchFilter::ALL.map(|filter| filter_words(filter).0)
}

/// What a row is, whatever it shows.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Id {
    /// Somebody, by their address.
    Person(String),
    Message(ResultKey),
}

/// What a row was made of: it is written again when the day or a name changes.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    Person(FoundPerson),
    Message(ResultRow),
}

/// A row of the results.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    id: Id,
    source: Source,
    pub(crate) heading: String,
    /// `shown.time` has the folder too: "9 Dec · Projects".
    pub(crate) shown: Shown,
    pub(crate) sender_marks: String,
    pub(crate) subject_marks: String,
    pub(crate) preview_marks: String,
    pub(crate) address: String,
    pub(crate) address_marks: String,
    /// "Mail from Mara", of a person.
    pub(crate) action: String,
}

impl Row for Item {
    type Id = Id;

    fn id(&self) -> &Id {
        &self.id
    }

    fn child(&self) -> bool {
        false
    }
}

impl Item {
    pub(crate) fn person(&self) -> bool {
        matches!(self.source, Source::Person(_))
    }

    /// The message, when it is on this computer.
    fn stored(&self) -> Option<MessageId> {
        match &self.id {
            Id::Message(ResultKey::Stored(id)) if self.draft_here().is_none() => Some(*id),
            _ => None,
        }
    }

    /// The draft it is, when only this computer has that.
    fn draft_here(&self) -> Option<DraftId> {
        match &self.source {
            Source::Message(ResultRow::Stored(found)) => found.message.draft_here(),
            _ => None,
        }
    }
}

/// What the object does after a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(SearchCommand),
    /// The reading pane shows this, in place of what the list has selected.
    Read(Selection),
    /// This result is chosen: commands are about it, whether it is read yet or not.
    Act(MessageId, Box<SelectionFacts>),
    /// The menu of the chosen row, which is what commands are about now.
    Menu(usize),
    /// The reading pane shows again what the list has selected.
    GiveBack,
    /// A row comes on screen; `None`: another search, from its top.
    Reveal(Option<usize>),
    Announce(String),
    Tell(Notice),
}

/// The words and states of the object.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) text: String,
    pub(crate) active: bool,
    pub(crate) state: &'static str,
    pub(crate) title: String,
    pub(crate) count_text: String,
    pub(crate) empty_title: String,
    pub(crate) empty_note: String,
    pub(crate) foot_text: String,
    pub(crate) server_text: String,
    pub(crate) best_first: bool,
    pub(crate) marking: i32,
    pub(crate) filter_texts: Vec<String>,
    pub(crate) filters_set: Vec<&'static str>,
    pub(crate) choice_texts: Vec<String>,
    pub(crate) choice_notes: Vec<String>,
    pub(crate) recents: Vec<String>,
    /// What the status bar says while the results are shown: how many there are, and where Esc goes.
    pub(crate) status: Option<(String, String)>,
    /// The two days that are searched between.
    pub(crate) dates: Option<(Day, Day)>,
}

/// What is on screen.
#[derive(Debug)]
struct Open {
    /// What was searched for.
    text: String,
    marks: SearchMarks,
    /// What was found; `None` when this computer's mail could not be searched.
    results: Option<SearchResults>,
}

/// A choice of the filter whose choices are open.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Choice {
    text: String,
    note: String,
    value: FilterValue,
}

pub(crate) struct SearchView {
    data: MailData,
    date_order: DateOrder,
    /// What is typed now.
    text: String,
    order: SearchOrder,
    /// The number of the last search.
    last: u64,
    /// The last search runs: its text is not empty, and it was not closed.
    running: bool,
    open: Option<Open>,
    /// Results whose rows are not there yet.
    coming: Option<SearchResults>,
    rows: Planned<Item>,
    /// The messages asked for last: the first, and how many.
    asked: (u32, u32),
    /// The messages whose rows are held.
    held: (u32, u32),
    current: Option<usize>,
    /// The message chosen last, until it is there to be read, and after.
    chosen: Option<ResultKey>,
    /// It is not known yet what the chosen row holds.
    choosing: bool,
    /// The search that was on its way when a row was chosen among the results before it: its first result
    /// is meant.
    first_of: Option<SearchId>,
    /// The search that was on its way when a row was opened among the results before it: the message stays when
    /// they are replaced.
    opened_during: Option<SearchId>,
    /// The chosen message that only the server has, until it is here.
    fetching: Option<Fetching>,
    /// The message that is read.
    reading: Option<MessageId>,
    /// The chosen draft that only this computer has.
    draft: Option<MessageId>,
    /// The message commands are about since a row was chosen; it may not be read yet, or never.
    acted: Option<MessageId>,
    /// The chosen result whose menu was asked for, while its message is still on its way.
    menu_for: Option<ResultKey>,
    choices: Vec<Choice>,
    choices_of: Option<SearchFilter>,
    recents: Vec<String>,
    /// Names of people by their address, for the "From" filter.
    names: HashMap<String, String>,
    marking: i32,
    /// The list that is behind the results.
    behind: Option<ListScope>,
    /// The agenda was there when the search began.
    over_agenda: bool,
    /// Where a result is read.
    room: Room,
    day: Option<i64>,
    effects: Vec<Effect>,
}

impl SearchView {
    /// `last` is the number of the last search before this object.
    pub(crate) fn new(calendar: &Calendar, last: u64) -> Self {
        Self {
            data: MailData::default(),
            date_order: calendar.date_order(),
            text: String::new(),
            order: SearchOrder::Newest,
            last,
            running: false,
            open: None,
            first_of: None,
            opened_during: None,
            fetching: None,
            coming: None,
            rows: Planned::default(),
            asked: (0, 0),
            held: (0, 0),
            current: None,
            chosen: None,
            choosing: false,
            reading: None,
            draft: None,
            acted: None,
            menu_for: None,
            choices: Vec::new(),
            choices_of: None,
            recents: Vec::new(),
            names: HashMap::new(),
            marking: 0,
            behind: None,
            over_agenda: false,
            room: Room::default(),
            day: Some(calendar.day().0),
            effects: vec![Effect::Send(SearchCommand::QueryRecents)],
        }
    }

    pub(crate) fn take_edits(&mut self) -> Vec<Edit<Item>> {
        self.rows.take()
    }

    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    pub(crate) fn same_rows(&self, rows: &Rows<Item>) -> bool {
        self.rows.rows() == rows
    }

    pub(crate) fn current(&self) -> Option<usize> {
        self.current
    }

    pub(crate) fn active(&self) -> bool {
        self.open.is_some()
    }

    fn send(&mut self, command: SearchCommand) {
        self.effects.push(Effect::Send(command));
    }

    fn id(&self) -> SearchId {
        SearchId(self.last)
    }

    // ----- What is searched for -----

    pub(crate) fn set_text(&mut self, text: &str, calendar: &Calendar) {
        if text == self.text {
            return;
        }
        text.clone_into(&mut self.text);
        self.search(calendar);
    }

    pub(crate) fn set_best_first(&mut self, best: bool, calendar: &Calendar) {
        let order = if best {
            SearchOrder::Best
        } else {
            SearchOrder::Newest
        };
        if order != self.order {
            self.order = order;
            if self.running {
                self.search(calendar);
            }
        }
    }

    /// Searches for what is typed now.
    fn search(&mut self, calendar: &Calendar) {
        self.date_order = calendar.date_order();
        // The choices stay until others are asked for: their menu is still closing, and the keyboard goes back
        // from it to the filter.
        self.first_of = None;
        self.opened_during = None;
        if !searches_for_anything(&self.text, self.date_order) {
            self.leave();
            return;
        }
        self.last += 1;
        self.running = true;
        self.coming = None;
        let request = SearchRequest {
            id: self.id(),
            text: self.text.clone(),
            order: self.order,
            date_order: self.date_order,
            week_start: calendar.week_start(),
        };
        self.send(SearchCommand::Search(request));
        self.ask(0, FIRST);
    }

    /// Ends the search: the folder and the message that were open are there again.
    pub(crate) fn close(&mut self) {
        self.text.clear();
        self.leave();
    }

    fn leave(&mut self) {
        if std::mem::take(&mut self.running) {
            let search = self.id();
            self.send(SearchCommand::Close { search });
        }
        self.coming = None;
        if self.open.take().is_none() {
            return;
        }
        self.rows.replace(Vec::new(), 0);
        self.rows.take_signals();
        self.held = (0, 0);
        self.forget_chosen();
        self.choices.clear();
        self.choices_of = None;
        self.marking += 1;
        self.effects.push(Effect::GiveBack);
    }

    fn forget_chosen(&mut self) {
        self.current = None;
        self.chosen = None;
        self.choosing = false;
        self.reading = None;
        self.fetching = None;
        self.draft = None;
        self.acted = None;
        self.menu_for = None;
    }

    /// No message is chosen any more. When nothing shows what was, commands must not be about it either.
    fn let_go(&mut self) {
        self.chosen = None;
        self.draft = None;
        self.menu_for = None;
        let acted = self.acted.take();
        if self.fetching.take().is_some() {
            self.effects.push(Effect::Read(Selection::default()));
        } else if acted.is_some() && (acted != self.reading || !self.room.reads()) {
            self.reading = None;
            self.effects.push(Effect::Read(Selection::default()));
        }
    }

    /// Other results are there now. Without the reading pane they have the place of the one that was opened.
    fn leave_opened(&mut self) {
        let shown =
            !self.room.beside() && (self.reading.take().is_some() | self.fetching.take().is_some());
        if shown {
            self.acted = None;
            self.effects.push(Effect::Read(Selection::default()));
        }
    }

    pub(crate) fn search_server(&mut self) {
        if self.running {
            let search = self.id();
            self.send(SearchCommand::SearchServer { search });
        }
    }

    // ----- What the core says -----

    pub(crate) fn apply(&mut self, event: &Event, calendar: &Calendar) {
        if self.data.apply(event) {
            if let Event::Mail(MailEvent::Sync(sync)) = event {
                self.synced(sync.account, &sync.status.activity);
            }
            if matches!(event, Event::Accounts(accounts) if accounts.is_empty()) {
                self.close();
            }
            return;
        }
        let Event::Search(event) = event else { return };
        match event {
            SearchEvent::Results(results) if self.is_current(results.search) => {
                self.results(results, calendar);
            }
            SearchEvent::Rows {
                search,
                revision,
                first,
                rows,
            } if self.is_current(*search) => self.rows(*revision, *first, rows, calendar),
            SearchEvent::Opened {
                search,
                result,
                message,
            } if self.is_current(*search) => self.opened(result, *message),
            SearchEvent::OpenFailed {
                search,
                result,
                problem,
            } if self.is_current(*search) && self.chosen.as_ref() == Some(result) => {
                self.menu_for = None;
                self.not_fetched(problem);
                // Where a message is read, the message itself says so.
                if self.fetching.is_none() || !self.room.reads() {
                    let text = self.not_opened(result, problem.reason);
                    self.effects.push(Effect::Tell(Notice::error(text)));
                }
            }
            SearchEvent::Choices { search, choices } if self.is_current(*search) => {
                self.chosen_from(choices);
            }
            SearchEvent::Recents(recents) => self.recents.clone_from(recents),
            SearchEvent::Failed { search, .. } if self.is_current(*search) => self.failed(),
            _ => {}
        }
    }

    fn is_current(&self, search: SearchId) -> bool {
        self.running && search == self.id()
    }

    /// The results on screen, when they are those of the search that runs.
    fn shown(&self) -> Option<&SearchResults> {
        let results = self.open.as_ref()?.results.as_ref()?;
        (results.search == self.id()).then_some(results)
    }

    fn results(&mut self, results: &SearchResults, calendar: &Calendar) {
        let same_rows = self
            .shown()
            .is_some_and(|shown| shown.revision == results.revision);
        if same_rows {
            let before = self.shown().map(|shown| shown.people.clone());
            let answered = self.shown().is_some_and(|shown| {
                matches!(shown.server, ServerSearch::Searching { .. })
                    && matches!(results.server, ServerSearch::Done { .. })
            });
            if let Some(open) = &mut self.open {
                open.results = Some(results.clone());
            }
            if before.as_ref() != Some(&results.people) {
                self.people_changed(calendar);
            }
            if answered {
                self.announce();
            }
        } else if messages(results) == 0 {
            self.put(results, 0, &[], calendar);
        } else {
            // They are shown with their rows, which the core reads now.
            self.coming = Some(results.clone());
        }
    }

    fn rows(&mut self, revision: u64, first: u32, rows: &[ResultRow], calendar: &Calendar) {
        if let Some(coming) = self.coming.take_if(|coming| coming.revision == revision) {
            if rows.is_empty() && first > 0 {
                // There are fewer than there were: the last of them are looked at.
                let start = messages(&coming).saturating_sub(FIRST);
                self.coming = Some(coming);
                self.ask(start, FIRST);
                return;
            }
            self.put(&coming, first, rows, calendar);
            return;
        }
        let Some(results) = self.shown().filter(|shown| shown.revision == revision) else {
            return;
        };
        let results = results.clone();
        self.read(&results, first, rows, calendar);
    }

    /// Shows results, with their messages from `first` on.
    fn put(
        &mut self,
        results: &SearchResults,
        first: u32,
        rows: &[ResultRow],
        calendar: &Calendar,
    ) {
        self.coming = None;
        let another = self.shown().is_none();
        let answered = self
            .shown()
            .is_some_and(|shown| matches!(shown.server, ServerSearch::Searching { .. }))
            && matches!(results.server, ServerSearch::Done { .. });
        for person in &results.people {
            self.learn(&person.mailbox);
        }
        if another {
            self.marking += 1;
            self.open = Some(Open {
                text: self.text.clone(),
                marks: SearchMarks::new(&self.text, self.date_order),
                results: Some(results.clone()),
            });
            let items = self.items(results, first, rows, calendar);
            self.rows.replace(items, total(results));
            self.rows.take_signals();
            let opened = self.opened_during.take().is_some() && self.room.opened();
            let first = self.first_of.take().is_some();
            if opened && !first {
                // Somebody reads it: it stays, whether it is among them or not.
                let rows = self.rows.rows();
                let place = self
                    .chosen
                    .as_ref()
                    .and_then(|key| rows.find(&Id::Message(key.clone())));
                self.current = place.map(|place| rows.before() + place);
                self.choosing = false;
            } else {
                // Its first message has the place of the one that was opened; people are not opened.
                let row = if opened { results.people.len() } else { 0 };
                self.choosing = first && row < total(results);
                self.current = self.choosing.then_some(row);
                if opened && self.choosing {
                    self.fetching = None;
                } else {
                    // The message that is read stays until another is chosen.
                    self.leave_opened();
                }
                self.let_go();
            }
            self.effects.push(Effect::Reveal(None));
        } else {
            if let Some(open) = &mut self.open {
                open.results = Some(results.clone());
            }
            let items = self.items(results, first, rows, calendar);
            self.rows
                .refresh(start(results, first), items, total(results));
            self.follow();
        }
        self.held = (first, count(rows));
        if another || answered {
            self.announce();
        }
        self.open_when_known();
    }

    /// Rows of the results that are shown.
    fn read(
        &mut self,
        results: &SearchResults,
        first: u32,
        rows: &[ResultRow],
        calendar: &Calendar,
    ) {
        if rows.is_empty() {
            return;
        }
        let end = first + count(rows);
        let (held_first, held_end) = (self.held.0, self.held.0 + self.held.1);
        let all = total(results);
        let mut items = self.items(results, first, rows, calendar);
        let at = start(results, first);
        if (first, end) == (held_first, held_end) {
            self.rows.refresh(at, items, all);
        } else if end < held_first || first > held_end {
            self.rows.place(at, items);
        } else {
            // They overlap or touch: what is held stays where it is, and says what it says now.
            let window = items.clone();
            let people = if first == 0 { results.people.len() } else { 0 };
            let place = |message: u32| (message.saturating_sub(first)) as usize + people;
            let after = if end > held_end {
                items.split_off(place(held_end))
            } else {
                Vec::new()
            };
            if first < held_first {
                items.truncate(place(held_first));
                self.rows.extend(End::Top, items, first > 0);
            }
            if !after.is_empty() {
                self.rows
                    .extend(End::Bottom, after, end < messages(results));
            }
            let last = at + (end - first) as usize + people - 1;
            self.rows.trim(at, last, 0);
            self.rows.refresh(at, window, all);
        }
        self.held = (first, end - first);
        self.follow();
        self.open_when_known();
    }

    /// The people above the messages are others, and the messages the same.
    fn people_changed(&mut self, calendar: &Calendar) {
        let Some(results) = self.shown().cloned() else {
            return;
        };
        for person in &results.people {
            self.learn(&person.mailbox);
        }
        let rows: Vec<ResultRow> = self
            .rows
            .rows()
            .held()
            .iter()
            .filter_map(|item| match &item.source {
                Source::Message(row) => Some(row.clone()),
                Source::Person(_) => None,
            })
            .collect();
        let first = self.held.0;
        let items = self.items(&results, first, &rows, calendar);
        self.rows
            .refresh(start(&results, first), items, total(&results));
        self.follow();
    }

    /// The mail of this computer could not be searched.
    fn failed(&mut self) {
        // What is shown of this search stays: only its choices, or a later look at it, failed.
        if self.shown().is_some() {
            return;
        }
        self.coming = None;
        self.marking += 1;
        self.open = Some(Open {
            text: self.text.clone(),
            marks: SearchMarks::new(&self.text, self.date_order),
            results: None,
        });
        self.rows.replace(Vec::new(), 0);
        self.rows.take_signals();
        self.held = (0, 0);
        self.current = None;
        self.choosing = false;
        if self.opened_during.take().is_none() || !self.room.opened() {
            self.leave_opened();
            self.let_go();
        }
        self.announce();
    }

    /// Follows the chosen row to where it is now, and what it is.
    fn follow(&mut self) {
        self.follow_row();
        let Some(draft) = self.draft else { return };
        let row = self.current.map(|current| self.rows.rows().get(current));
        match row {
            // It is scrolled far away.
            Some(None) => {}
            Some(Some(row)) if row.id == Id::Message(ResultKey::Stored(draft)) => {
                if row.draft_here().is_some() {
                    self.act_on_chosen();
                } else {
                    // The server has it now: it is read like any other.
                    self.draft = None;
                    self.choosing = true;
                }
            }
            _ => self.let_go(),
        }
    }

    fn follow_row(&mut self) {
        let signals = self.rows.take_signals();
        let Some(mut at) = self.current else { return };
        for signal in signals {
            if let Ok(next) = signal.follow(at) {
                at = next;
            } else {
                self.current = None;
                break;
            }
        }
        if self.current.is_some() {
            self.current = Some(at);
        }
        // A row that was read again elsewhere, or that is a stored message since it was opened.
        let Some(chosen) = &self.chosen else { return };
        let read = self.reading.map(ResultKey::Stored);
        let rows = self.rows.rows();
        let found = [Some(chosen), read.as_ref()]
            .into_iter()
            .flatten()
            .find_map(|key| rows.find(&Id::Message(key.clone())));
        if let Some(found) = found {
            self.current = Some(rows.before() + found);
        } else if self
            .current
            .is_some_and(|current| rows.get(current).is_some())
        {
            // Another message stands there now.
            self.current = None;
        }
    }

    // ----- The rows -----

    fn items(
        &self,
        results: &SearchResults,
        first: u32,
        rows: &[ResultRow],
        calendar: &Calendar,
    ) -> Vec<Rc<Item>> {
        let mut items = Vec::with_capacity(rows.len() + results.people.len());
        if first == 0 {
            let people = results.people.iter().cloned().enumerate();
            items.extend(people.filter_map(|(at, person)| {
                let heading = if at == 0 { "People" } else { "" };
                self.item(Source::Person(person), heading.to_owned(), calendar)
            }));
        }
        let messages = (first..).zip(rows);
        items.extend(messages.filter_map(|(at, row)| {
            let heading = heading(results, at);
            self.item(Source::Message(row.clone()), heading, calendar)
        }));
        items.into_iter().map(Rc::new).collect()
    }

    fn item(&self, source: Source, heading: String, calendar: &Calendar) -> Option<Item> {
        let marks = &self.open.as_ref()?.marks;
        Some(match &source {
            Source::Person(person) => {
                let who = &person.mailbox;
                let sender = message_text::from(Some(who));
                let address = who.address.as_str();
                let address = if address == sender { "" } else { address };
                let spoken = if address.is_empty() {
                    sender.clone()
                } else {
                    format!("{sender}, {address}")
                };
                Item {
                    id: Id::Person(who.address.key()),
                    heading,
                    sender_marks: marks.of(SearchField::From, &sender),
                    address: address.to_owned(),
                    address_marks: marks.of(SearchField::From, address),
                    action: format!("Mail from {}", message_text::first_name(who)),
                    subject_marks: String::new(),
                    preview_marks: String::new(),
                    shown: Shown {
                        sender,
                        initials: message_text::letters(who),
                        spoken_name: spoken,
                        count: 1,
                        ..Shown::default()
                    },
                    source,
                }
            }
            Source::Message(row) => {
                let (mut shown, folder, snippet, to) = self.message(row, calendar);
                let marks_of = if to {
                    SearchField::To
                } else {
                    SearchField::From
                };
                if let Some(folder) = &folder {
                    let time = std::mem::take(&mut shown.time);
                    // "9 Dec in Projects" is easier to listen to than a dot.
                    shown.time = format!("{time} in {folder}");
                    shown.spoken_name = message_text::spoken(&shown, Some(&shown.subject));
                    shown.time = format!("{time} · {folder}");
                }
                let mut preview_marks = String::new();
                if let Some(snippet) = snippet {
                    (shown.preview, preview_marks) = part(snippet);
                }
                Item {
                    id: Id::Message(row.key()),
                    heading,
                    sender_marks: marks.of(marks_of, &shown.sender),
                    subject_marks: marks.of(SearchField::Subject, &shown.subject),
                    preview_marks,
                    address: String::new(),
                    address_marks: String::new(),
                    action: String::new(),
                    shown,
                    source,
                }
            }
        })
    }

    /// What a message says, its folder, the part of its text that was found, and whether its line of
    /// names says who it is to.
    fn message<'a>(
        &self,
        row: &'a ResultRow,
        calendar: &Calendar,
    ) -> (Shown, Option<&'a str>, Option<&'a Snippet>, bool) {
        match row {
            ResultRow::Stored(found) => {
                let own = self.data.account(found.message.account);
                let own = own.map_or("", |account| account.address.as_str());
                let role = Some(found.role);
                let mut shown = message_text::row(&found.message, None, role, own, calendar);
                shown.count = found.conversation_count.max(1);
                shown.spoken_name = message_text::spoken(&shown, Some(&shown.subject));
                (
                    shown,
                    Some(found.folder.as_str()),
                    found.snippet.as_ref(),
                    is_outgoing(found.message.draft, role),
                )
            }
            ResultRow::OnServer(found) => {
                let role = found.folder.as_ref().map(|(_, role)| *role);
                (
                    on_server(found, role, calendar),
                    found.folder.as_ref().map(|(name, _)| name.as_str()),
                    found.snippet.as_ref(),
                    is_outgoing(found.message.draft, role),
                )
            }
        }
    }

    /// Writes the held rows again when the day is another one.
    pub(crate) fn tick(&mut self, calendar: &Calendar) {
        let today = Some(calendar.day().0);
        if std::mem::replace(&mut self.day, today) == today || self.open.is_none() {
            return;
        }
        let mut rows = std::mem::take(&mut self.rows);
        rows.renew(|item, _| self.item(item.source.clone(), item.heading.clone(), calendar));
        self.rows = rows;
        self.rows.take_signals();
    }

    /// The rows `first` to `last` are on screen.
    pub(crate) fn show_rows(&mut self, first: usize, last: usize) {
        let Some(results) = self.shown() else { return };
        let people = results.people.len();
        let all = messages(results);
        if all == 0 || self.coming.is_some() {
            return;
        }
        let place = |row: usize| {
            u32::try_from(row.saturating_sub(people))
                .unwrap_or(u32::MAX)
                .min(all - 1)
        };
        let (first, last) = (place(first), place(last.max(first)));
        let near = (
            first.saturating_sub(NEAR),
            last.saturating_add(NEAR).min(all - 1),
        );
        let covers = |(start, count): (u32, u32)| start <= near.0 && near.1 < start + count;
        if covers(self.asked) {
            return;
        }
        let start = first.saturating_sub(MARGIN);
        self.ask(start, last - start + 1 + MARGIN);
    }

    fn ask(&mut self, first: u32, count: u32) {
        let (search, count) = (self.id(), count.min(MAX_ROWS));
        self.asked = (first, count);
        self.send(SearchCommand::RequestRows {
            search,
            first,
            count,
        });
    }

    // ----- Choosing a result -----

    pub(crate) fn select(&mut self, row: usize) {
        if row >= self.rows.rows().len() {
            return;
        }
        self.first_of = (self.running && self.shown().is_none()).then(|| self.id());
        self.menu_for = None;
        let same = self.current == Some(row);
        self.current = Some(row);
        if same && self.chosen.is_some() {
            if self.draft.is_some() {
                // It may have been thrown away and brought back since.
                self.act_on_chosen();
            }
            self.fetch_again();
            return;
        }
        self.chosen = None;
        self.choosing = true;
        self.open_when_known();
    }

    /// A row was clicked, or Enter pressed on it: it is chosen, and its message stands where one is read. While the
    /// results of the next search are on their way the first row stands for their first; any other was meant
    /// itself.
    pub(crate) fn open(&mut self, row: usize) {
        self.select(row);
        self.opened_during = self.first_of;
        let first = self.open.as_ref().and_then(|open| open.results.as_ref());
        if first.is_none_or(|results| row != results.people.len()) {
            self.first_of = None;
        }
    }

    /// The menu of a message: it is chosen, and the menu comes when commands are about it. A message that only
    /// the server has is fetched first.
    pub(crate) fn open_menu(&mut self, row: usize) {
        if !self.is_message(row) {
            return;
        }
        self.select(row);
        let is_ready = match &self.chosen {
            Some(ResultKey::Stored(_)) => true,
            Some(ResultKey::OnServer { .. }) => self.reading.is_some(),
            None => false,
        };
        if is_ready {
            self.effects.push(Effect::Menu(row));
        } else {
            self.menu_for.clone_from(&self.chosen);
        }
    }

    /// Commands are about the chosen row.
    fn act_on_chosen(&mut self) {
        let row = self.current.and_then(|row| self.rows.rows().get(row));
        let Some(item) = row else { return };
        let Source::Message(ResultRow::Stored(found)) = &item.source else {
            return;
        };
        let message = &found.message;
        let known = facts_of(std::iter::once(RowFacts {
            message,
            count: 1,
            unread: u32::from(!message.read),
            flagged: item.shown.flagged,
        }));
        let id = message.id;
        self.acted = Some(id);
        self.effects.push(Effect::Act(id, Box::new(known)));
    }

    /// Whether a row is a message, not somebody.
    pub(crate) fn is_message(&self, row: usize) -> bool {
        self.rows.rows().get(row).is_some_and(|item| !item.person())
    }

    /// The draft of a result that only this computer has.
    pub(crate) fn draft_here_at(&self, row: usize) -> Option<DraftId> {
        self.rows.rows().get(row)?.draft_here()
    }

    /// The next result, or the one before.
    pub(crate) fn step(&mut self, step: isize) {
        let count = self.rows.rows().len();
        if count == 0 {
            return;
        }
        let to = match self.current {
            None => 0,
            Some(current) => current.saturating_add_signed(step).min(count - 1),
        };
        self.select(to);
        self.effects.push(Effect::Reveal(Some(to)));
    }

    /// Opens the chosen row once it is known what it is.
    fn open_when_known(&mut self) {
        if !self.choosing {
            return;
        }
        let Some(row) = self.current.and_then(|row| self.rows.rows().get(row)) else {
            return;
        };
        let Id::Message(key) = row.id.clone() else {
            // Somebody: what is read stays.
            self.choosing = false;
            self.let_go();
            return;
        };
        let on_server = match &row.source {
            Source::Message(ResultRow::OnServer(found)) => Some(found.clone()),
            _ => None,
        };
        self.choosing = false;
        let is_here = row.draft_here().is_some();
        self.draft = match &key {
            ResultKey::Stored(id) if is_here => Some(*id),
            _ => None,
        };
        if is_here {
            // There is nothing of it to read: it is only written on, or thrown away.
            self.reading = None;
            self.fetching = None;
            self.chosen = Some(key);
            self.effects.push(Effect::Read(Selection::default()));
            self.act_on_chosen();
            return;
        }
        // A key pressed right after is about this one, not about what is still read.
        self.act_on_chosen();
        if let Some(found) = on_server {
            // It takes a moment. What was read before must not look like the chosen one meanwhile.
            self.reading = None;
            self.acted = None;
            self.fetching = self.to_fetch(&found);
            self.show_fetching();
        } else {
            self.fetching = None;
        }
        self.chosen = Some(key.clone());
        let search = self.id();
        self.send(SearchCommand::Open {
            search,
            result: key,
        });
    }

    /// What is shown of a message while it is fetched.
    fn to_fetch(&self, found: &ServerMessage) -> Option<Fetching> {
        let own = &self.data.account(found.account)?.address;
        Some(Fetching {
            message: Box::new(ReadMessage::on_server(found, own)?),
            body: BodyState::Loading,
        })
    }

    fn show_fetching(&mut self) {
        self.effects.push(Effect::Read(Selection {
            fetching: self.fetching.clone(),
            ..Selection::default()
        }));
    }

    /// The server didn't give the chosen message: it says why in the place of its text.
    fn not_fetched(&mut self, problem: &Problem) {
        let Some(fetching) = &mut self.fetching else {
            return;
        };
        fetching.body = match problem.reason {
            ProblemReason::Offline => BodyState::Offline,
            ProblemReason::NotFound => BodyState::Gone,
            _ => BodyState::Error(problem.clone()),
        };
        self.show_fetching();
    }

    /// "Try again", or the row once more: asks the server again for the message it didn't give.
    pub(crate) fn fetch_again(&mut self) {
        let (Some(result), Some(fetching)) = (self.chosen.clone(), &mut self.fetching) else {
            return;
        };
        if !self.running || fetching.body == BodyState::Loading {
            return;
        }
        fetching.body = BodyState::Loading;
        self.show_fetching();
        let search = self.id();
        self.send(SearchCommand::Open { search, result });
    }

    /// An account has a connection again: what waited for that is fetched.
    fn synced(&mut self, account: AccountId, activity: &Activity) {
        let waits = self.fetching.as_ref().is_some_and(|fetching| {
            fetching.message.message.account == account && fetching.body == BodyState::Offline
        });
        if waits && !matches!(activity, Activity::Offline { .. }) {
            self.fetch_again();
        }
    }

    fn opened(&mut self, result: &ResultKey, message: MessageId) {
        if self.chosen.as_ref() != Some(result) {
            return;
        }
        self.fetching = None;
        self.reading = Some(message);
        let rows = self.rows.rows();
        let after = self.current.map_or(rows.len(), |current| current + 1);
        let ahead = (after..rows.len())
            .map_while(|row| rows.get(row))
            .filter_map(Item::stored)
            .take(MAX_AHEAD)
            .collect();
        self.effects.push(Effect::Read(Selection {
            target: Some(ReadingTarget::Message(message)),
            ahead,
            fetching: None,
        }));
        if self.menu_for.take().is_some()
            && let Some(row) = self.current
        {
            self.effects.push(Effect::Menu(row));
        }
    }

    fn not_opened(&self, result: &ResultKey, reason: ProblemReason) -> String {
        match reason {
            ProblemReason::Offline => {
                "You're offline, and this message is only on the server.".to_owned()
            }
            ProblemReason::NotFound => "This message isn't there any more.".to_owned(),
            ProblemReason::SignInAgain => match result {
                ResultKey::OnServer { account, .. } => {
                    format!("{}.", self.data.needs_words(*account))
                }
                ResultKey::Stored(_) => "Couldn't open this message.".to_owned(),
            },
            ProblemReason::Busy | ProblemReason::NoAnswer => {
                let account = match result {
                    ResultKey::OnServer { account, .. } => Some(*account),
                    ResultKey::Stored(_) => None,
                };
                let whose = inside(self.data.server_name(account));
                format!("Couldn't get this message: {whose} didn't answer.")
            }
            _ => "Couldn't open this message.".to_owned(),
        }
    }

    /// "Mail from Mara": their mail, in place of the words that found them.
    pub(crate) fn mail_from(&mut self, row: usize, calendar: &Calendar) {
        let person = match self.rows.rows().get(row).map(|item| &item.source) {
            Some(Source::Person(person)) => person.mailbox.clone(),
            _ => return,
        };
        self.learn(&person);
        let text = mail_from(&self.text, self.date_order, person.address.as_str());
        self.set_text(&text, calendar);
    }

    // ----- Filters -----

    pub(crate) fn open_filter(&mut self, id: &str) {
        self.choices.clear();
        self.choices_of = filter_named(id);
        let of = match self.choices_of {
            Some(SearchFilter::From) => ChoicesOf::From,
            Some(SearchFilter::Folder) => ChoicesOf::Folder,
            Some(SearchFilter::Date) => {
                self.choices.extend(RANGES.map(|(text, range)| Choice {
                    text: text.to_owned(),
                    note: String::new(),
                    value: FilterValue::Date(range),
                }));
                return;
            }
            _ => return,
        };
        if self.running {
            let search = self.id();
            self.send(SearchCommand::RequestChoices { search, of });
        }
    }

    fn chosen_from(&mut self, choices: &Choices) {
        let (filter, choices) = match choices {
            Choices::From(people) => {
                for person in people {
                    self.learn(&person.mailbox);
                }
                let choices = people.iter().map(|person| {
                    let who = &person.mailbox;
                    let text = message_text::from(Some(who));
                    let address = who.address.as_str();
                    Choice {
                        note: if address == text { "" } else { address }.to_owned(),
                        text,
                        value: FilterValue::From(address.to_owned()),
                    }
                });
                (SearchFilter::From, choices.collect())
            }
            Choices::Folder(folders) => {
                let several = self.data.accounts().len() > 1;
                let choices = folders.iter().map(|found| {
                    let (account, name) = (found.folder.account, found.folder.name.as_str());
                    let twice = several && self.is_elsewhere(account, name);
                    let address = self.data.account(account).filter(|_| twice);
                    Choice {
                        text: name.to_owned(),
                        note: if several { self.data.name(account) } else { "" }.to_owned(),
                        value: FilterValue::Folder {
                            name: name.to_owned(),
                            account: address.map(|account| account.address.clone()),
                        },
                    }
                });
                (SearchFilter::Folder, choices.collect())
            }
        };
        // Answers come in the order they were asked for, but another filter may be open by now.
        if self.choices_of == Some(filter) {
            self.choices = choices;
        }
    }

    /// Whether another account has a folder of this name.
    fn is_elsewhere(&self, account: AccountId, name: &str) -> bool {
        let others = self.data.accounts().iter().filter(|a| a.id != account);
        others
            .filter_map(|other| self.data.tree(other.id))
            .flat_map(|tree| &tree.rows)
            .any(|folder| folder.name.as_str().eq_ignore_ascii_case(name))
    }

    pub(crate) fn choose(&mut self, id: &str, index: usize, calendar: &Calendar) {
        if self.choices_of.is_none() || self.choices_of != filter_named(id) {
            return;
        }
        if let Some(choice) = self.choices.get(index) {
            let value = choice.value.clone();
            self.set(&value, calendar);
        }
    }

    /// Sets a filter that has no choices.
    pub(crate) fn set_filter(&mut self, id: &str, calendar: &Calendar) {
        let value = match filter_named(id) {
            Some(SearchFilter::Unread) => FilterValue::Unread,
            Some(SearchFilter::Flagged) => FilterValue::Flagged,
            Some(SearchFilter::Files) => FilterValue::Files,
            _ => return,
        };
        self.set(&value, calendar);
    }

    /// Between two days, both included.
    pub(crate) fn set_dates(&mut self, first: Day, last: Day, calendar: &Calendar) {
        self.set(
            &FilterValue::Date(DateRange::Between(first, last)),
            calendar,
        );
    }

    fn set(&mut self, value: &FilterValue, calendar: &Calendar) {
        let text = set_filter(&self.text, self.date_order, value);
        self.set_text(&text, calendar);
    }

    pub(crate) fn clear_filter(&mut self, id: &str, calendar: &Calendar) {
        if let Some(filter) = filter_named(id) {
            let text = clear_filter(&self.text, self.date_order, filter);
            self.set_text(&text, calendar);
        }
    }

    fn learn(&mut self, who: &Mailbox) {
        if !who.name.as_str().is_empty() {
            self.names
                .insert(who.address.key(), who.name.as_str().to_owned());
        }
    }

    /// The name of somebody whose address is searched for.
    fn name_of<'a>(&'a self, address: &'a str) -> &'a str {
        let key = address_key(address);
        let known = self.names.get(&key);
        let from = |item: &'a Rc<Item>| match &item.source {
            Source::Message(ResultRow::Stored(found)) => found.message.from.as_ref(),
            Source::Message(ResultRow::OnServer(found)) => found.message.from.as_ref(),
            Source::Person(_) => None,
        };
        let in_rows = || {
            self.rows
                .rows()
                .held()
                .iter()
                .filter_map(from)
                .find(|who| who.address.key() == key)
                .map(|who| who.name.as_str())
                .filter(|name| !name.is_empty())
        };
        known
            .map(String::as_str)
            .or_else(in_rows)
            .unwrap_or(address)
    }

    /// What a filter that is set says.
    fn filter_text(
        &self,
        filter: SearchFilter,
        value: Option<&FilterValue>,
        typed: &[String],
        calendar: &Calendar,
    ) -> String {
        let as_typed = || capital(&typed.join(", "));
        match value {
            Some(FilterValue::From(who)) => format!("From {}", self.name_of(who)),
            Some(FilterValue::Date(DateRange::Between(first, last))) if first == last => {
                calendar.brief(*first)
            }
            Some(FilterValue::Date(DateRange::Between(first, last))) => {
                format!("{} to {}", calendar.brief(*first), calendar.brief(*last))
            }
            Some(FilterValue::Date(range)) => RANGES
                .iter()
                .find(|(_, other)| other == range)
                .map_or_else(as_typed, |(text, _)| (*text).to_owned()),
            Some(FilterValue::Folder { name, account }) => {
                let of = account.as_deref().map(|address| {
                    let key = address_key(address);
                    let known = self
                        .data
                        .accounts()
                        .iter()
                        .find(|account| address_key(&account.address) == key);
                    known.map_or(address, |account| self.data.name(account.id))
                });
                match of {
                    Some(of) => format!("{} · {of}", capital(name)),
                    None => capital(name),
                }
            }
            Some(FilterValue::Unread | FilterValue::Flagged | FilterValue::Files) => {
                filter_words(filter).1.to_owned()
            }
            None if filter == SearchFilter::From => format!("From {}", typed.join(", ")),
            None => as_typed(),
        }
    }

    // ----- Recent searches -----

    pub(crate) fn use_recent(&mut self, index: usize, calendar: &Calendar) {
        if let Some(text) = self.recents.get(index).cloned() {
            self.set_text(&text, calendar);
        }
    }

    /// It is gone at once: the core says the same a moment later.
    pub(crate) fn remove_recent(&mut self, index: usize) {
        if index < self.recents.len() {
            let text = self.recents.remove(index);
            self.send(SearchCommand::ForgetRecent(text));
        }
    }

    pub(crate) fn clear_recents(&mut self) {
        self.recents.clear();
        self.send(SearchCommand::ClearRecents);
    }

    // ----- In an open message -----

    /// Where the words are in a part of the open message.
    pub(crate) fn marks_of(&self, field: &str, text: &str) -> String {
        let field = match field {
            "subject" => SearchField::Subject,
            "body" => SearchField::Body,
            _ => return String::new(),
        };
        self.open
            .as_ref()
            .map_or_else(String::new, |open| open.marks.of(field, text))
    }

    // ----- What it says -----

    /// The list that Esc goes back to.
    pub(crate) fn set_behind(&mut self, scope: ListScope) {
        self.behind = Some(scope);
    }

    pub(crate) fn set_room(&mut self, room: Room) {
        self.room = room;
    }

    pub(crate) fn set_over_agenda(&mut self, over: bool) {
        self.over_agenda = over;
    }

    /// The words that are searched for, without the filters.
    fn words<'a>(&self, text: &'a str) -> std::borrow::Cow<'a, str> {
        let mut words = std::borrow::Cow::Borrowed(text.trim());
        for filter in SearchFilter::ALL {
            let shorter = clear_filter(&words, self.date_order, filter);
            if shorter != words {
                words = shorter.trim().to_owned().into();
            }
        }
        words
    }

    /// "5 results for “budget”".
    fn count_sentence(&self, open: &Open) -> String {
        let words = self.words(&open.text);
        let about = |what: String| {
            if words.is_empty() {
                what
            } else {
                format!("{what} for “{words}”")
            }
        };
        let Some(results) = &open.results else {
            return "Couldn't search the mail on this computer".to_owned();
        };
        match messages(results) {
            _ if results.more_here => about(format!("{} or more results", grouped(results))),
            0 if results.people.is_empty() => about("No results".to_owned()),
            0 if results.people.len() == 1 => about("1 person".to_owned()),
            0 => about(format!("{} people", results.people.len())),
            1 => about("1 result".to_owned()),
            _ => about(format!("{} results", grouped(results))),
        }
    }

    fn announce(&mut self) {
        if let Some(open) = &self.open {
            let text = self.count_sentence(open);
            self.effects.push(Effect::Announce(text));
        }
    }

    pub(crate) fn face(&self, calendar: &Calendar) -> Face {
        let set = filters_set(&self.text, self.date_order);
        let mut face = Face {
            text: self.text.clone(),
            active: self.active(),
            state: "empty",
            best_first: self.order == SearchOrder::Best,
            marking: self.marking,
            filter_texts: SearchFilter::ALL
                .iter()
                .map(|filter| {
                    let set = set.iter().find(|set| set.filter == *filter);
                    set.map_or_else(
                        || filter_words(*filter).1.to_owned(),
                        |set| self.filter_text(*filter, set.value.as_ref(), &set.typed, calendar),
                    )
                })
                .collect(),
            filters_set: set.iter().map(|set| filter_words(set.filter).0).collect(),
            choice_texts: self.choices.iter().map(|c| c.text.clone()).collect(),
            choice_notes: self.choices.iter().map(|c| c.note.clone()).collect(),
            recents: self.recents.clone(),
            dates: set.iter().find_map(|set| match set.value {
                Some(FilterValue::Date(DateRange::Between(first, last))) => Some((first, last)),
                _ => None,
            }),
            ..Face::default()
        };
        let Some(open) = &self.open else { return face };
        let words = self.words(&open.text);
        let about = |what: &str| {
            if words.is_empty() {
                what.to_owned()
            } else {
                format!("{what} for “{words}”")
            }
        };
        face.title = about("Results");
        face.status = Some((self.count_sentence(open), self.way_back()));
        let Some(results) = &open.results else {
            "Couldn't search the mail on this computer".clone_into(&mut face.empty_title);
            "Try again in a moment.".clone_into(&mut face.empty_note);
            return face;
        };
        match &results.server {
            ServerSearch::Ready => "Search on the server",
            ServerSearch::Done { failed, .. } if !failed.is_empty() => "Try again",
            _ => "",
        }
        .clone_into(&mut face.server_text);
        face.foot_text = self.searched(results, calendar);
        if self.rows.rows().len() > 0 {
            face.state = "rows";
            face.count_text = match messages(results) {
                0 => String::new(),
                _ if results.more_here => format!("{}+", grouped(results)),
                _ => grouped(results),
            };
        } else {
            face.empty_title = about("No results");
            face.empty_note = match &results.server {
                // What is so about the server is said in place of the advice.
                ServerSearch::Offline | ServerSearch::Searching { .. } => face.foot_text.clone(),
                ServerSearch::Done {
                    failed,
                    left_out,
                    cut,
                    ..
                } if !(failed.is_empty() && left_out.is_empty() && cut.is_empty()) => {
                    face.foot_text.clone()
                }
                _ if results.waiting > 0 => face.foot_text.clone(),
                _ => "Check the spelling, try fewer words, or look further back.".to_owned(),
            };
        }
        face
    }

    /// "Esc goes back to Inbox".
    fn way_back(&self) -> String {
        let name = match self.behind {
            _ if self.over_agenda => "Agenda",
            Some(scope) => self.data.name_of(scope),
            None => "",
        };
        if name.is_empty() {
            "Esc goes back".to_owned()
        } else {
            format!("Esc goes back to {name}")
        }
    }

    /// What was searched.
    fn searched(&self, results: &SearchResults, calendar: &Calendar) -> String {
        let here = || {
            let mut text = match results.back_to {
                Some(back_to) => format!(
                    "Searched the mail on this computer, back to {}.",
                    calendar.since(back_to)
                ),
                None => "Searched the mail on this computer.".to_owned(),
            };
            if results.waiting > 0 {
                text.push(' ');
                text.push_str(&thousands(results.waiting));
                text.push_str(" messages are still being made ready for searching.");
            }
            text
        };
        match &results.server {
            ServerSearch::Ready | ServerSearch::Unavailable => here(),
            ServerSearch::Offline => {
                "You're offline, so only the mail on this computer was searched.".to_owned()
            }
            ServerSearch::Searching { accounts } => match self.data.whose_servers(accounts) {
                Some(company) => format!("Searching {company}…"),
                None => match self.who(accounts) {
                    Some(Who { names, .. }) => format!("Searching {names}…"),
                    None => "Searching the server…".to_owned(),
                },
            },
            ServerSearch::Done {
                asked,
                cut,
                failed,
                left_out,
            } => self.answered(asked, cut, failed, left_out),
        }
    }

    /// The accounts in a sentence: "Work", "Work and Personal", "3 accounts"; `None` for none.
    fn who(&self, accounts: &[AccountId]) -> Option<Who> {
        let names: Vec<&str> = accounts
            .iter()
            .map(|id| self.data.name(*id))
            .filter(|name| !name.is_empty())
            .collect();
        let names = match names.as_slice() {
            [] => return None,
            [one] => {
                return Some(Who {
                    names: (*one).to_owned(),
                    is_one: true,
                });
            }
            [one, other] => format!("{one} and {other}"),
            more => format!("{} accounts", more.len()),
        };
        Some(Who {
            names,
            is_one: false,
        })
    }

    /// How the servers' search went: a sentence for each thing that is so.
    fn answered(
        &self,
        asked: &[AccountId],
        cut: &[AccountId],
        failed: &[(AccountId, Problem)],
        left_out: &[AccountId],
    ) -> String {
        let (sign_in, silent): (Vec<_>, Vec<_>) = failed
            .iter()
            .partition(|(_, problem)| problem.reason == ProblemReason::SignInAgain);
        let of = |some: Vec<&(AccountId, Problem)>| -> Vec<AccountId> {
            some.into_iter().map(|(id, _)| *id).collect()
        };
        let one = |who: &Who, one: &'static str, several: &'static str| {
            if who.is_one { one } else { several }
        };
        let mut sentences = Vec::new();
        if let Some(who) = self.who(&of(silent)) {
            let server = one(&who, "server", "servers");
            sentences.push(format!("Couldn't search the {server} of {}.", who.names));
        }
        if let Some(who) = self.who(&of(sign_in)) {
            let need = one(&who, "needs", "need");
            let server = one(&who, "its server is", "their servers are");
            sentences.push(format!(
                "{} {need} you to sign in again before {server} searched.",
                who.names
            ));
        }
        if let Some(who) = self.who(left_out) {
            let server = one(&who, "server", "servers");
            let its = one(&who, "its", "their");
            sentences.push(format!(
                "The {server} of {} can't search for this. Only {its} mail on this computer was searched.",
                who.names
            ));
        }
        if let Some(who) = self.who(cut) {
            let it = one(&who, "it", "they");
            sentences.push(format!(
                "{} gave only a part of what {it} found. Another word or a filter narrows it down.",
                who.names
            ));
        }
        if !sentences.is_empty() {
            return sentences.join(" ");
        }
        if !failed.is_empty() {
            // Of accounts that have left meanwhile.
            return "Couldn't search on the server.".to_owned();
        }
        let server = if asked.len() > 1 { "servers" } else { "server" };
        format!("Searched the mail on this computer and on the {server}.")
    }

    // ----- For the log -----

    /// The numbers of what is shown: messages, people, messages of the server.
    pub(crate) fn counts(&self) -> (u32, usize, u32) {
        let results = self.open.as_ref().and_then(|open| open.results.as_ref());
        results.map_or((0, 0, 0), |results| {
            (messages(results), results.people.len(), results.on_server)
        })
    }

    pub(crate) fn server_state(&self) -> &'static str {
        let results = self.open.as_ref().and_then(|open| open.results.as_ref());
        match results.map(|results| &results.server) {
            None => "",
            Some(ServerSearch::Ready) => "ready",
            Some(ServerSearch::Offline) => "offline",
            Some(ServerSearch::Searching { .. }) => "searching",
            Some(ServerSearch::Done { failed, .. }) if failed.is_empty() => "done",
            Some(ServerSearch::Done { .. }) => "failed",
            Some(ServerSearch::Unavailable) => "unavailable",
        }
    }
}

fn messages(results: &SearchResults) -> u32 {
    results.here.saturating_add(results.on_server)
}

/// How many rows the results are.
fn total(results: &SearchResults) -> usize {
    results.people.len() + messages(results) as usize
}

fn count(rows: &[ResultRow]) -> u32 {
    u32::try_from(rows.len()).unwrap_or(u32::MAX)
}

/// The row where the messages from `first` on begin; the people stand before the first message.
fn start(results: &SearchResults, first: u32) -> usize {
    if first == 0 {
        0
    } else {
        results.people.len() + first as usize
    }
}

fn heading(results: &SearchResults, message: u32) -> String {
    if message == results.here {
        format!("On the server · {}", thousands(results.on_server))
    } else if message == 0 && !results.people.is_empty() {
        "Messages".to_owned()
    } else {
        String::new()
    }
}

fn grouped(results: &SearchResults) -> String {
    thousands(messages(results))
}

/// "10,000".
pub(crate) fn thousands(number: u32) -> String {
    let digits = number.to_string();
    let mut text = String::with_capacity(digits.len() + 3);
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

fn is_outgoing(draft: bool, role: Option<FolderRole>) -> bool {
    draft || matches!(role, Some(FolderRole::SentItems | FolderRole::Drafts))
}

/// How much of the text stands before the first match, in characters: a row has one line for it, and the
/// match has to be in sight.
const BEFORE_MATCH: usize = 24;

/// Where the part that is shown begins: a few words before the first match.
fn beginning(snippet: &Snippet) -> usize {
    let Some(before) = snippet
        .matches
        .first()
        .and_then(|first| snippet.text.get(..first.start))
    else {
        return 0;
    };
    let Some((at, _)) = before.char_indices().rev().nth(BEFORE_MATCH) else {
        return 0;
    };
    // At the next word, unless the match is in the middle of a very long one.
    before[at..]
        .find(char::is_whitespace)
        .map_or(at, |space| at + space + 1)
}

/// Accounts as a sentence names them.
struct Who {
    names: String,
    is_one: bool,
}

/// A part of a text with its marks, and dots where it was cut.
fn part(snippet: &Snippet) -> (String, String) {
    const DOTS: &str = "…";
    let from = beginning(snippet);
    let before = if snippet.cut_start || from > 0 {
        DOTS
    } else {
        ""
    };
    let after = if snippet.cut_end { DOTS } else { "" };
    let text = format!("{before}{}{after}", &snippet.text[from..]);
    let moved: Vec<_> = snippet
        .matches
        .iter()
        .map(|range| range.start - from + before.len()..range.end - from + before.len())
        .collect();
    let marks = utf16_marks(&text, &moved);
    (text, marks)
}

/// What a message says that only the server has.
fn on_server(found: &ServerMessage, role: Option<FolderRole>, calendar: &Calendar) -> Shown {
    let message = &found.message;
    let to = is_outgoing(message.draft, role);
    let face = if to {
        message.to.first()
    } else {
        message.from.as_ref()
    };
    let sealed = message_text::is_sealed(message.protection, &message.subject);
    let mut shown = Shown {
        sender: if to {
            let count = u32::try_from(message.to.len()).unwrap_or(u32::MAX);
            message_text::recipients(&message.to, count)
        } else {
            message_text::from(message.from.as_ref())
        },
        initials: face.map_or_else(String::new, message_text::letters),
        time: calendar.time(message.received_at),
        subject: message_text::subject_of(&message.subject, sealed),
        preview: message_text::preview_of(message.preview.as_str(), sealed),
        locked: message_text::is_locked(message.protection),
        sealed,
        count: 1,
        unread: !message.read,
        draft: message.draft,
        importance: message.importance == Importance::High,
        invitation: message.is_invitation(),
        attachments: message.has_attachments,
        flagged: message.flag == FlagStatus::Flagged,
        ..Shown::default()
    };
    shown.spoken_name = message_text::spoken(&shown, Some(&shown.subject));
    shown
}

#[cfg(test)]
#[path = "search_view_tests.rs"]
mod tests;
