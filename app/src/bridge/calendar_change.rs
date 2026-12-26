//! The conversation about a change in the calendar (ARCHITECTURE §9.14, DESIGN §3.28, §3.29): what the user does goes to the core, which
//! does it, asks something first or says why not. One change is talked about at a time; what is done meanwhile waits for its turn.
//!
//! What was agreed to is kept with the change and sent again with the next answer, never by itself: the core asks anew when somebody else
//! wrote to the event meanwhile. Plain Rust, tested without Qt.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use my_mail_core::calendar::{
    Act, After, Agreed, Answer, Asks, CalendarCommand, CalendarEvent, Cannot, Decision, Deed,
    EventRecord, FormAct, FormEnd, ItemCall, ItemChangeId, Key, ListedCalendar, Marked, MoveLosses,
    MoveMails, MovePlace, Moving, NotNow, Question, Reply, Stands, TellingChoice, ToldGuests,
    WaitingChange, Which, WhyNot,
};
use my_mail_core::{
    AccountId, AccountKind, CalendarId, Command, Day, Event, Mailbox, Subject, Timestamp,
};

use super::calendar_change_text::{self as words, Doing, FEW, Line, Route, What};
use super::event_desk::FormId;
use super::event_details_view::recipient;
use super::event_windows_view::name as name_of_window;
use super::mail_data::MailData;
use super::meeting_proposal_view::OfCalendar;
use super::reading_view::{Notice, Offer};
use super::when::Calendar;
use super::{calendar_since as since_cut, calendars_text, calendars_view};

/// What the sentences about a change need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct About {
    pub(crate) title: String,
    /// Whose calendar it is in, for a new event where it goes.
    pub(crate) calendar: Option<CalendarId>,
    pub(crate) doing: Doing,
    /// The day of this one meeting.
    pub(crate) day: Option<Day>,
    /// The day and time it was dropped at: "11:00", "Thu 17 December".
    pub(crate) dropped: Option<String>,
    /// The piece it was asked at; -1 for none.
    pub(crate) row: i32,
}

/// What the user wants.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Wish {
    Act(Act),
    /// What stands in this form is to be sent.
    Form(FormId),
    /// This is to be done with the event of this form, in whose window it is asked about.
    Of(FormId, Act),
}

impl Wish {
    const fn act(&self) -> Option<&Act> {
        match self {
            Self::Act(act) | Self::Of(_, act) => Some(act),
            Self::Form(_) => None,
        }
    }

    const fn form(&self) -> Option<FormId> {
        match self {
            Self::Act(_) => None,
            Self::Form(form) | Self::Of(form, _) => Some(*form),
        }
    }
}

/// A change on its way through the questions.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Asked {
    request: u64,
    wish: Wish,
    agreed: Agreed,
    about: About,
    /// The event's own window in which it was asked for, by its number: what has to be asked is asked there.
    window: Option<u64>,
    /// It is one of several meetings of a series that are asked about in turn: each is named by its day.
    names_day: bool,
}

/// What is on the screen as a question.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Open {
    Act {
        asked: Box<Asked>,
        question: Box<Question>,
        was_changed: bool,
    },
    /// The guests of a change that is let go or decided about may have got mail.
    Heard(Box<WaitingChange>, CalendarCommand, Option<u64>),
    /// A change that stopped wants to know something.
    Stopped(Box<WaitingChange>, Option<u64>),
    /// Others go with a change that is let go. With the mail of its guests that was told of before.
    GoesWith(Box<WaitingChange>, ToldGuests, Option<u64>),
    /// The mails about what this notice says would go readable to people the user always encrypts to.
    Readable {
        id: i64,
        marked: Marked,
        window: Option<u64>,
    },
    /// What happened to a series while it was cut.
    Since(Box<After>),
}

/// Whether this change still waits.
fn is_there(waiting: &[WaitingChange], change: &WaitingChange) -> bool {
    waiting.iter().any(|one| one.id == change.id)
}

/// The same, and the change is what it is now, with those that go with it.
fn is_as_now(waiting: &[WaitingChange], change: &mut WaitingChange) -> bool {
    let now = waiting.iter().find(|one| one.id == change.id);
    if let Some(now) = now {
        change.clone_from(now);
    }
    now.is_some()
}

/// Whether there is something to be shown of what happened while a series was cut.
fn has_dialog(after: &After) -> bool {
    matches!(
        since_cut::what(after),
        since_cut::What::Later | since_cut::What::Earlier
    )
}

/// The same as it is now: its meetings can be found by now. `false` once it was read, here or by the other button.
fn is_news(all: &[After], after: &mut After) -> bool {
    let now = all.iter().find(|one| one.id == after.id && has_dialog(one));
    if let Some(now) = now {
        after.clone_from(now);
    }
    now.is_some()
}

/// A choice of "Which ones do you want to change?".
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Choice {
    pub(crate) id: &'static str,
    pub(crate) text: String,
    pub(crate) below: String,
    pub(crate) keys: &'static str,
    pub(crate) group: &'static str,
}

/// One of the two cards.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Card {
    pub(crate) id: &'static str,
    pub(crate) title: &'static str,
    pub(crate) words: String,
}

/// The question as it is drawn. `kind` is empty for none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Face {
    pub(crate) kind: &'static str,
    /// The form that is to be sent, or the event's own window, in which it is asked; empty for the calendar's own.
    pub(crate) owner: String,
    pub(crate) size: &'static str,
    pub(crate) row: i32,
    pub(crate) dragged: bool,
    pub(crate) notice: &'static str,
    pub(crate) title: String,
    pub(crate) words: Vec<String>,
    pub(crate) choices: Vec<Choice>,
    pub(crate) lines: Vec<Line>,
    pub(crate) cards: Vec<Card>,
    pub(crate) card: &'static str,
    pub(crate) remark: &'static str,
    pub(crate) remember: String,
    pub(crate) remembered: bool,
    pub(crate) message_label: &'static str,
    /// What was written before the same was asked again.
    pub(crate) message: String,
    pub(crate) act: &'static str,
    pub(crate) tone: &'static str,
    pub(crate) can_act: bool,
    pub(crate) act_note: &'static str,
    pub(crate) other: &'static str,
    pub(crate) back: &'static str,
    pub(crate) focused: &'static str,
}

impl Face {
    /// With no question open, the words of the last one stay: its dialog is still fading away.
    pub(crate) fn or_fading(self, last: &Self) -> Self {
        if self.kind.is_empty() {
            Self {
                kind: "",
                ..last.clone()
            }
        } else {
            self
        }
    }
}

impl Default for Face {
    fn default() -> Self {
        Self {
            kind: "",
            owner: String::new(),
            size: "middle",
            row: -1,
            dragged: false,
            notice: "",
            title: String::new(),
            words: Vec::new(),
            choices: Vec::new(),
            lines: Vec::new(),
            cards: Vec::new(),
            card: "",
            remark: "",
            remember: String::new(),
            remembered: false,
            message_label: "",
            message: String::new(),
            act: "",
            tone: "primary",
            can_act: true,
            act_note: "",
            other: "",
            back: "Go back",
            focused: "act",
        }
    }
}

/// What the user decides about a change that stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Resolve {
    /// Do it all the same, once more, or after what is asked about it.
    GoOn,
    LetGo,
}

/// What the object does after a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(CalendarCommand),
    Tell(Notice),
    /// The same for one of several: they are said one after the other, and once the user is done with it this is sent.
    TellInTurn(Notice, Option<CalendarCommand>),
    /// The same with a second button, which stands before the notice's own.
    TellBoth(Notice, (&'static str, Offer)),
    /// The toast of a change that can be taken back until its time is over: which step and its words. `starts`
    /// for its first words.
    Count {
        step: i64,
        notice: Notice,
        /// The button before Undo.
        second: Option<(&'static str, Offer)>,
        starts: bool,
    },
    /// That time is over, or it was taken back.
    CountOver(i64),
    /// What was dropped goes back to its place, as nothing came of it.
    PutBack,
    /// It is where it was dropped.
    Landed,
    /// A new event is stored, or won't be: `false` keeps the panel that wrote it.
    Made(bool),
    /// It couldn't be stored, and why: whoever wrote it says so, with the way back to what was typed.
    NotMade(String),
    /// Nothing came of sending this form: it can be written on. With why, where something in it has to be put right.
    FormStays(FormId, Option<Cannot>),
    /// Nothing came of what was asked for in this window of an event.
    WindowStays(u64),
    /// The calendar shows this meeting, or its day where it isn't there.
    Show(Option<Key>, Day),
    /// Nobody can tell whether something was changed while a series was cut: a toast says it, in turn.
    LookOver(Box<After>),
    /// It is read what comes along with an event that is moved, or that is over.
    Checking(bool),
    /// It is somebody else's meeting, and the time it was dropped at can be proposed.
    Propose(Box<OfCalendar>),
    /// Nothing came of proposing another time for this meeting: what was chosen and written is kept for the next time.
    ProposalStays(Key),
}

/// A toast that counts down.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Counting {
    step: i64,
    until: Timestamp,
    about: About,
    tells: usize,
    silent: bool,
    /// Writes to those who are told.
    message: Option<Offer>,
    /// The seconds that were said last.
    said: u64,
}

/// The conversation.
#[derive(Debug, Default)]
pub(crate) struct ChangeLogic {
    data: MailData,
    calendars: Vec<ListedCalendar>,
    last: u64,
    /// Those that wait for their turn; the first of them is with the core, or asks something.
    queue: VecDeque<Asked>,
    open: Option<Open>,
    /// What else has to be asked: it is shown once the open question is over, which nothing takes away but its own answer.
    later: VecDeque<Open>,
    /// What was chosen of the cards, and the check box under them.
    card: Option<TellingChoice>,
    remembered: bool,
    counting: Option<Counting>,
    /// The step whose toast is gone since its time was over, for an Undo that comes just then.
    past: Option<(i64, About)>,
    /// What is still to be said or done after changes, and which of it was said since my-mail began.
    after: Vec<After>,
    said: BTreeSet<i64>,
    /// The same for what the server keeps in another way than it was wished, and for series that were cut while nobody could tell.
    kept_otherwise: BTreeSet<i64>,
    looked_over: BTreeSet<i64>,
    /// The moves that go on for a day of which it was said.
    late: BTreeSet<ItemChangeId>,
    /// "Checking what comes along…" is in the status bar.
    checks: bool,
    /// When it began.
    began: Option<Timestamp>,
    waiting: Vec<WaitingChange>,
    /// What the user decided about each change that waits, and in which window, until it is known that it held.
    decided: BTreeMap<ItemChangeId, (CalendarCommand, Option<u64>)>,
    /// The mails the user wanted sent, by the number of the notice they are about, and in which window.
    mailed: BTreeMap<i64, (CalendarCommand, Option<u64>)>,
    /// Goes up with every question, so that the same one is shown again.
    pub(crate) serial: i32,
    effects: Vec<Effect>,
}

const BY_MAIL: &str = "mail";
const NOBODY: &str = "nobody";

/// The user has my-mail tell the people of this change.
fn tell_by_mail(id: i64) -> Offer {
    Offer::Send(Command::Calendar(CalendarCommand::TellByMail { id }))
}

/// The same for those a mail was held back from: the toast named them, and why.
fn tell_held(id: i64, agreed: Marked) -> CalendarCommand {
    CalendarCommand::TellReadably { id, agreed }
}

impl ChangeLogic {
    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        let checks = self.is_checking();
        if std::mem::replace(&mut self.checks, checks) != checks {
            self.effects.push(Effect::Checking(checks));
        }
        std::mem::take(&mut self.effects)
    }

    /// Whether the core reads what would come along with a move. What was agreed to is only stored.
    fn is_checking(&self) -> bool {
        let mut questions = self.open.iter().chain(&self.later);
        self.queue.front().is_some_and(|first| {
            // One that stopped is worked out anew.
            let is_anew = matches!(first.wish.act(), Some(Act::GoOn { .. }))
                && matches!(first.about.doing, Doing::Move { .. });
            (is_anew || matches!(first.wish.act(), Some(Act::Move { .. })))
                && !first.agreed.losses
                && !questions.any(|open| {
                    matches!(open, Open::Act { asked, .. } if asked.request == first.request)
                })
        })
    }

    /// Whether a toast counts down: somebody has to call `tick` meanwhile.
    pub(crate) const fn is_counting(&self) -> bool {
        self.counting.is_some()
    }

    // ----- What the user does -----

    /// Does something with an event, asked for in the calendar.
    pub(crate) fn act(&mut self, act: Act, about: About) {
        self.act_in(act, about, None);
    }

    /// Does something with an event, asked for in this window of its own.
    pub(crate) fn act_in(&mut self, act: Act, about: About, window: Option<u64>) {
        // A key that is held down asks for the same again before the first is answered.
        let is_there = |asked: &Asked| asked.wish.act() == Some(&act);
        let is_once = matches!(act, Act::Delete { .. } | Act::Copy { .. });
        if is_once && self.queue.iter().any(is_there) {
            return;
        }
        self.wish(Wish::Act(act), about, window);
    }

    /// Makes a copy of this meeting in the calendar for new events, and says where it is.
    pub(crate) fn copy(&mut self, key: Key, title: String) {
        let Some(to) = self.for_new_events() else {
            return;
        };
        let about = About {
            title,
            calendar: Some(to),
            doing: Doing::Copy(self.name_of(Some(to))),
            day: None,
            dropped: None,
            row: -1,
        };
        self.act(Act::Copy { key, to }, about);
    }

    /// Sends what stands in a form; once at a time.
    pub(crate) fn send_form(&mut self, form: FormId, about: About) {
        self.wish_in(form, Wish::Form(form), about);
    }

    /// Does this with the event of a form, whose other values are as they were.
    pub(crate) fn act_of_form(&mut self, form: FormId, act: Act, about: About) {
        self.wish_in(form, Wish::Of(form, act), about);
    }

    fn wish_in(&mut self, form: FormId, wish: Wish, about: About) {
        if self
            .queue
            .iter()
            .all(|asked| asked.wish.form() != Some(form))
        {
            self.wish(wish, about, None);
        }
    }

    fn wish(&mut self, wish: Wish, about: About, window: Option<u64>) {
        self.last += 1;
        self.queue.push_back(Asked {
            request: self.last,
            wish,
            agreed: Agreed::default(),
            about,
            window,
            names_day: false,
        });
        if self.queue.len() == 1 {
            self.send_first();
        }
    }

    fn send_first(&mut self) {
        if let Some(first) = self.queue.front() {
            let (request, agreed) = (first.request, first.agreed);
            self.effects.push(Effect::Send(match &first.wish {
                Wish::Act(act) | Wish::Of(_, act) => CalendarCommand::Act {
                    request,
                    act: act.clone(),
                    agreed,
                },
                Wish::Form(form) => CalendarCommand::Form {
                    form: *form,
                    act: FormAct::Send { request, agreed },
                },
            }));
        }
    }

    /// The first of the queue is over: the next one's turn.
    fn over(&mut self) {
        self.queue.pop_front();
        self.send_first();
        self.show_next();
    }

    /// Asks for the same again, with what was agreed to now. It is another request, so that a late answer to the first one is none to this.
    fn again(&mut self, mut asked: Asked) {
        self.last += 1;
        asked.request = self.last;
        if let Some(first) = self.queue.front_mut() {
            *first = asked;
        }
        self.send_first();
    }

    fn close(&mut self) -> Option<Open> {
        self.card = None;
        self.remembered = false;
        self.serial = self.serial.wrapping_add(1);
        self.open.take()
    }

    /// Asks this, or lets it wait for the question that is open: somebody waits for the answer to that one, and it would never come.
    fn show(&mut self, open: Open) {
        let is_same = |one: &Open| match (one, &open) {
            (Open::Stopped(one, _), Open::Stopped(new, _))
            | (Open::GoesWith(one, ..), Open::GoesWith(new, ..)) => one.id == new.id,
            (Open::Since(one), Open::Since(new)) => one.id == new.id,
            (Open::Readable { id: one, .. }, Open::Readable { id: new, .. }) => one == new,
            _ => false,
        };
        // Asked for once more, it is asked once.
        self.later.retain(|one| !is_same(one));
        if self.open.as_ref().is_some_and(|one| !is_same(one)) {
            self.later.push_back(open);
            return;
        }
        self.card = None;
        self.remembered = false;
        self.serial = self.serial.wrapping_add(1);
        self.open = Some(open);
    }

    /// The question that waited longest, when no other is open.
    fn show_next(&mut self) {
        if self.open.is_none()
            && let Some(next) = self.later.pop_front()
        {
            self.show(next);
        }
    }

    /// Decides about a change that stopped, or gives it up.
    fn decide(&mut self, id: ItemChangeId, command: CalendarCommand, window: Option<u64>) {
        self.decided.insert(id, (command.clone(), window));
        self.effects.push(Effect::Send(command));
    }

    /// The user has my-mail tell people by mail: what is asked about that is asked in this window of the event, or in the calendar.
    pub(crate) fn mail(&mut self, command: CalendarCommand, window: Option<u64>) {
        if let CalendarCommand::TellByMail { id } | CalendarCommand::TellReadably { id, .. } =
            &command
        {
            self.mailed.insert(*id, (command.clone(), window));
        }
        self.effects.push(Effect::Send(command));
    }

    /// What the user says about a change that stopped, in this window of the event or in the calendar.
    pub(crate) fn resolve(&mut self, change: &WaitingChange, how: Resolve, window: Option<u64>) {
        let (id, knows) = (change.id, ToldGuests::default());
        let begins_anew = change.moved.as_ref().is_some_and(|moved| moved.begins_anew);
        // The notice of a move that left nothing behind says what mail the guests may have. Of any other it says nothing of them.
        let knows = if begins_anew && how == Resolve::LetGo {
            both(change)
        } else {
            knows
        };
        match (how, change.stands) {
            (Resolve::GoOn, Stands::Failed(_) | Stands::Asks(_)) if begins_anew => {
                self.go_on_with(change, window);
            }
            (Resolve::LetGo, _) if !change.needed_by.is_empty() => {
                self.show(Open::GoesWith(Box::new(change.clone()), knows, window));
            }
            (Resolve::LetGo, _) => {
                let with = Vec::new();
                self.decide(id, CalendarCommand::LetGo { id, knows, with }, window);
            }
            (Resolve::GoOn, Stands::Failed(_)) => {
                self.decide(id, CalendarCommand::TryAgain { id }, window);
            }
            (Resolve::GoOn, Stands::Asks(Asks::WhoTells { .. })) => {
                self.show(Open::Stopped(Box::new(change.clone()), window));
            }
            (Resolve::GoOn, Stands::Asks(Asks::LosesSomething | Asks::WholeSeries)) => {
                self.go_on_with(change, window);
            }
            (Resolve::GoOn, Stands::Asks(_)) => {
                let decision = Decision::GoOn;
                self.decide(
                    id,
                    CalendarCommand::Decide {
                        id,
                        decision,
                        knows,
                    },
                    window,
                );
            }
            (Resolve::GoOn, Stands::OnItsWay { .. }) => {}
        }
    }

    /// What the change comes to is asked first.
    fn go_on_with(&mut self, change: &WaitingChange, window: Option<u64>) {
        let place = |place: Option<&MovePlace>| place.map(|place| place.calendar);
        let moved = change.moved.as_ref();
        let about = About {
            title: change.title.clone(),
            calendar: moved.and_then(|moved| place(moved.from.as_ref())),
            doing: moved.map_or(Doing::Change, |moved| Doing::Move {
                to: self.name_of(place(moved.to.as_ref())),
                series: moved.is_series,
            }),
            day: None,
            dropped: None,
            row: -1,
        };
        self.act_in(Act::GoOn { id: change.id }, about, window);
    }

    /// An event's own window closed: a question in it has nobody to answer it, which is the way back. What else was asked for there is asked
    /// about in the calendar.
    pub(crate) fn window_closed(&mut self, window: u64) {
        self.later.retain_mut(|open| match open {
            Open::Act { asked, .. } => {
                asked.window.take_if(|of| *of == window);
                true
            }
            Open::Heard(_, _, of)
            | Open::Stopped(_, of)
            | Open::GoesWith(_, _, of)
            | Open::Readable { window: of, .. } => *of != Some(window),
            Open::Since(_) => true,
        });
        if self.owner_window() == Some(window) {
            self.back();
        }
        for asked in &mut self.queue {
            asked.window.take_if(|of| *of == window);
        }
        let decided = self.decided.values_mut();
        for (_, of) in decided.chain(self.mailed.values_mut()) {
            of.take_if(|of| *of == window);
        }
    }

    /// The event's own window the open question belongs to.
    fn owner_window(&self) -> Option<u64> {
        match self.open.as_ref()? {
            Open::Act { asked, .. } => asked.window,
            Open::Heard(_, _, window)
            | Open::Stopped(_, window)
            | Open::GoesWith(_, _, window)
            | Open::Readable { window, .. } => *window,
            Open::Since(_) => None,
        }
    }

    /// The way back: nothing changes.
    pub(crate) fn back(&mut self) {
        match self.close() {
            Some(Open::Act { asked, .. }) => {
                self.nothing_came(&asked);
                self.over();
            }
            Some(
                Open::Heard(..) | Open::Stopped(..) | Open::GoesWith(..) | Open::Readable { .. },
            ) => self.show_next(),
            // "Got it": it was read.
            Some(Open::Since(after)) => self.since_seen(after.id),
            None => {}
        }
    }

    /// One of the lines of "Which ones do you want to change?".
    pub(crate) fn choose(&mut self, id: &str) {
        let which = match id {
            "one" => Which::OnlyThis,
            "later" => Which::ThisAndLater,
            "all" => Which::All,
            _ => return self.back(),
        };
        if let Some(Open::Act { mut asked, .. }) = self.close() {
            asked.agreed.which = Some(which);
            self.again(*asked);
        }
    }

    pub(crate) fn set_card(&mut self, id: &str) {
        self.card = match id {
            BY_MAIL => Some(TellingChoice::ByMail),
            NOBODY => Some(TellingChoice::Nobody),
            _ => None,
        };
    }

    /// "Always do this", which is for one account: where none can be named there is nothing to keep it for.
    pub(crate) fn set_remembered(&mut self, on: bool) {
        let account = match &self.open {
            Some(Open::Act { question, .. }) => match &**question {
                Question::WhoTells { account, .. } => Some(*account),
                _ => None,
            },
            Some(Open::Stopped(change, _)) => match change.stands {
                Stands::Asks(Asks::WhoTells { account, .. }) => account,
                _ => None,
            },
            _ => None,
        };
        self.remembered = on && account.is_some();
    }

    /// The main button, with the message that goes with a cancellation.
    pub(crate) fn act_on(&mut self, message: &str) {
        let (card, remembered) = (self.card, self.remembered);
        if self.asks_who() && card.is_none() {
            return;
        }
        match self.close() {
            Some(Open::Act {
                mut asked,
                question,
                ..
            }) => {
                match *question {
                    Question::Which { .. } => {}
                    Question::Cancel { .. } => {
                        asked.agreed.cancels = true;
                        if let Wish::Act(Act::Delete { note, .. }) = &mut asked.wish {
                            message.trim().clone_into(note);
                        }
                    }
                    Question::WhoTells { .. } => {
                        asked.agreed.tells = card.map(|choice| (choice, remembered));
                    }
                    Question::LaterLose(_)
                    | Question::SeriesLoses(_)
                    | Question::Move { .. }
                    | Question::CopyNotPrivate => {
                        asked.agreed.losses = true;
                    }
                    Question::WholeSeries => asked.agreed.which = Some(Which::All),
                    Question::SecondMail { told, .. } => asked.agreed.knows = told,
                    Question::GoesWith { .. } => asked.agreed.goes_with = true,
                }
                self.again(*asked);
            }
            Some(Open::Heard(change, command, window)) => {
                // More of them may have heard by the time it gets there, which is asked about again.
                self.decide(change.id, knowing(command, both(&change)), window);
                self.show_next();
            }
            Some(Open::Stopped(change, window)) => {
                let decision = card.map_or(Decision::GoOn, |choice| Decision::Tell {
                    choice,
                    always: remembered,
                });
                self.decide(
                    change.id,
                    CalendarCommand::Decide {
                        id: change.id,
                        decision,
                        knows: ToldGuests::default(),
                    },
                    window,
                );
                self.show_next();
            }
            Some(Open::GoesWith(change, knows, window)) => {
                // Only those the question named: should there be more by the time it gets there, it comes again.
                let (id, with) = (change.id, change.needed_by);
                self.decide(id, CalendarCommand::LetGo { id, knows, with }, window);
                self.show_next();
            }
            Some(Open::Since(after)) => {
                let shown = since_cut::shows(&after);
                self.effects
                    .extend(shown.map(|(key, day)| Effect::Show(Some(key), day)));
                self.since_seen(after.id);
            }
            Some(Open::Readable { id, marked, window }) => {
                self.mail(tell_held(id, marked), window);
                self.show_next();
            }
            None => {}
        }
    }

    // ----- A series that was cut -----

    /// "Show what", in the bar of the calendar.
    pub(crate) fn show_since(&mut self, id: i64) {
        let after = self.after.iter().find(|one| one.id == id);
        if let Some(after) = after.filter(|one| has_dialog(one)) {
            self.show(Open::Since(Box::new(after.clone())));
        }
    }

    /// The user has read it, or doesn't want to.
    pub(crate) fn since_seen(&mut self, id: i64) {
        self.effects
            .push(Effect::Send(CalendarCommand::SeenCut { id }));
        self.show_next();
    }

    /// A press on a day leads to its meeting. The bar stays: there may be more to look at.
    pub(crate) fn open_day(&mut self, line: i32, day: i32) {
        let Some(Open::Since(after)) = &self.open else {
            return;
        };
        let place = usize::try_from(line).ok().zip(usize::try_from(day).ok());
        let meeting = place.and_then(|(line, day)| since_cut::meeting(after, line, day));
        if let Some((key, day)) = meeting {
            self.close();
            self.effects.push(Effect::Show(key, day));
            self.show_next();
        }
    }

    /// "Cancel them there…": the question before each of them. The bar stays until the user has read the rest.
    pub(crate) fn act_line(&mut self, line: i32) {
        let Some(Open::Since(after)) = &self.open else {
            return;
        };
        let line = usize::try_from(line).ok();
        let Some(meetings) = line.and_then(|line| since_cut::to_cancel(after, line)) else {
            return;
        };
        let title = after.title.clone();
        self.close();
        for (key, day) in meetings {
            // The dialog can be opened once more while they are asked about.
            let is_there = |asked: &Asked| matches!(asked.wish.act(), Some(Act::Delete { key: there, .. }) if *there == key);
            if self.queue.iter().any(is_there) {
                continue;
            }
            self.last += 1;
            self.queue.push_back(Asked {
                request: self.last,
                wish: Wish::Act(Act::Delete {
                    key,
                    note: String::new(),
                }),
                agreed: Agreed {
                    which: Some(Which::OnlyThis),
                    ..Agreed::default()
                },
                about: About {
                    title: title.clone(),
                    calendar: None,
                    doing: Doing::Delete,
                    day: Some(day),
                    dropped: None,
                    row: -1,
                },
                window: None,
                names_day: true,
            });
            if self.queue.len() == 1 {
                self.send_first();
            }
        }
        self.show_next();
    }

    /// The button beside it: "Change only this one".
    pub(crate) fn other(&mut self) {
        if let Some(Open::Act { mut asked, .. }) = self.close() {
            asked.agreed = Agreed {
                which: Some(Which::OnlyThis),
                ..Agreed::default()
            };
            self.again(*asked);
        }
    }

    fn asks_who(&self) -> bool {
        match &self.open {
            Some(Open::Act { question, .. }) => matches!(**question, Question::WhoTells { .. }),
            Some(Open::Stopped(change, _)) => {
                matches!(change.stands, Stands::Asks(Asks::WhoTells { .. }))
            }
            _ => false,
        }
    }

    // ----- What the core tells -----

    /// Whether an event says something of this: only those are handed to [`Self::apply`], which takes in no other.
    pub(crate) fn wants(event: &Event) -> bool {
        matches!(
            event,
            Event::Accounts(_)
                | Event::Calendar(
                    CalendarEvent::Calendars(_)
                        | CalendarEvent::Done { .. }
                        | CalendarEvent::Asks { .. }
                        | CalendarEvent::CannotBeDone { .. }
                        | CalendarEvent::OnlyTheirs { .. }
                        | CalendarEvent::CanPropose { .. }
                        | CalendarEvent::NothingToDo { .. }
                        | CalendarEvent::FormEnded { .. }
                        | CalendarEvent::Undone { .. }
                        | CalendarEvent::Changes(_)
                        | CalendarEvent::After(_)
                        | CalendarEvent::NotMailed { .. }
                        | CalendarEvent::TellingAsks { .. }
                        | CalendarEvent::Stopped(_)
                        | CalendarEvent::MayHaveHeard(_)
                        | CalendarEvent::MoreGoes(_)
                        | CalendarEvent::TooLate { .. }
                        | CalendarEvent::NotWritten { .. }
                )
        )
    }

    /// Takes in an event; false when it says nothing of this.
    #[allow(clippy::too_many_lines)] // One list of what the core can say.
    pub(crate) fn apply(&mut self, event: &Event, now: Timestamp) -> bool {
        self.began.get_or_insert(now);
        if !Self::wants(event) {
            return false;
        }
        let Event::Calendar(event) = event else {
            return self.data.apply(event);
        };
        match event {
            CalendarEvent::Calendars(listed) => self.calendars.clone_from(listed),
            CalendarEvent::Done {
                request,
                step,
                undo_until,
                tells,
                whom,
            } => {
                let Some(asked) = self.answered(*request) else {
                    return false;
                };
                let message = self.message(&asked.about, whom);
                let told = (*tells, message);
                self.done(&asked, *step, *undo_until, told, now);
                self.over();
            }
            CalendarEvent::Asks {
                request,
                question,
                was_changed,
            } => {
                let Some(asked) = self.answered(*request) else {
                    return false;
                };
                self.show(Open::Act {
                    asked: Box::new(asked),
                    question: question.clone(),
                    was_changed: *was_changed,
                });
            }
            CalendarEvent::CannotBeDone { request, why } => return self.cannot(*request, *why),
            CalendarEvent::OnlyTheirs { request, organiser } => {
                let Some(asked) = self.answered(*request) else {
                    return false;
                };
                self.tell_error(words::only_theirs(organiser.label()));
                self.nothing_came(&asked);
                self.over();
            }
            CalendarEvent::CanPropose {
                request,
                now,
                wanted,
                organiser,
            } => {
                let who = organiser.as_ref().map_or("", Mailbox::label);
                return self.can_propose(*request, *now, *wanted, who);
            }
            CalendarEvent::NothingToDo { request } => {
                let Some(asked) = self.answered(*request) else {
                    return false;
                };
                self.nothing_came(&asked);
                self.over();
            }
            CalendarEvent::FormEnded { form, end } if !matches!(end, FormEnd::Sent { .. }) => {
                self.form_ended(*form);
            }
            CalendarEvent::Undone { step, is_done } => {
                let past = self.past.take_if(|past| past.0 == *step);
                let counted = self.counting.take_if(|counting| counting.step == *step);
                if counted.is_some() {
                    self.effects.push(Effect::CountOver(*step));
                }
                if !is_done {
                    tracing::info!("a change was on its way already and could not be taken back");
                    let about = counted
                        .map(|counted| counted.about)
                        .or(past.map(|(_, about)| about));
                    let text = about.map(|about| words::too_late(&about.doing, &about.title));
                    self.effects.extend(text.map(|text| {
                        Effect::Tell(Notice {
                            text,
                            offer: None,
                            error: false,
                            undoable: false,
                        })
                    }));
                }
            }
            CalendarEvent::Changes(waiting) => {
                self.waiting.clone_from(waiting);
                // Nothing is asked about one that is settled by now.
                self.later.retain_mut(|open| match open {
                    Open::Stopped(change, _) => is_there(waiting, change),
                    Open::GoesWith(change, ..) | Open::Heard(change, ..) => {
                        is_as_now(waiting, change)
                    }
                    Open::Act { .. } | Open::Since(_) | Open::Readable { .. } => true,
                });
                if let Some(Open::GoesWith(change, ..) | Open::Heard(change, ..)) = &mut self.open
                    && !is_as_now(waiting, change)
                {
                    self.close();
                    self.show_next();
                }
                self.decided
                    .retain(|id, _| waiting.iter().any(|one| one.id == *id));
                self.tell_late(waiting);
            }
            CalendarEvent::After(after) => self.left_after(after),
            CalendarEvent::NotMailed { id } => self.not_mailed(*id),
            CalendarEvent::TellingAsks { id, marked } => self.would_go_readable(*id, marked),
            CalendarEvent::Stopped(change) => self.stopped(change),
            CalendarEvent::MayHaveHeard(change) => {
                // Only what the user just did about it can be meant.
                if let Some((command, window)) = self.decided.remove(&change.id) {
                    self.show(Open::Heard(change.clone(), command, window));
                }
            }
            CalendarEvent::MoreGoes(change) => {
                // It can have been let go in the list of calendars, too.
                let (knows, window) = match self.decided.remove(&change.id) {
                    Some((CalendarCommand::LetGo { knows, .. }, window)) => (knows, window),
                    _ => (ToldGuests::default(), None),
                };
                self.show(Open::GoesWith(change.clone(), knows, window));
            }
            CalendarEvent::TooLate { id } => {
                let decided = self.decided.remove(id);
                let was_let_go = matches!(decided, Some((CalendarCommand::LetGo { .. }, _)));
                let text = words::not_waiting(self.title_of(*id), was_let_go);
                self.effects.push(Effect::Tell(Notice {
                    text,
                    offer: None,
                    error: false,
                    undoable: false,
                }));
            }
            CalendarEvent::NotWritten { id } => {
                // The same once more, and never something else: what was decided elsewhere is offered there.
                let again = self.decided.get(id).map(|(command, _)| {
                    let again = Offer::Send(Command::Calendar(command.clone()));
                    ("Try again", again)
                });
                let text = words::not_stored(self.title_of(*id));
                self.effects.push(Effect::Tell(Notice {
                    offer: again,
                    ..Notice::error(text)
                }));
            }
            _ => return false,
        }
        true
    }

    /// A move that goes on for a day is said once, and goes on.
    fn tell_late(&mut self, waiting: &[WaitingChange]) {
        self.late
            .retain(|id| waiting.iter().any(|one| one.id == *id));
        for change in waiting {
            let moved = change.moved.as_ref();
            let is_late = moved.is_some_and(|moved| moved.is_late && !moved.is_said);
            if !is_late || !self.late.insert(change.id) {
                continue;
            }
            let notice = Notice {
                offer: shows(change),
                ..Notice::error(words::late(&change.title))
            };
            // Not said again at the next start, once the user is done with it.
            let said = CalendarCommand::SaidLate { id: change.id };
            self.effects.push(Effect::TellInTurn(notice, Some(said)));
        }
    }

    /// A move stopped; false when something is asked about it that has a question of its own.
    fn move_stopped(&mut self, change: &WaitingChange, moved: &Moving) -> bool {
        if change.stands == Stands::Failed(WhyNot::Gone) {
            let notice = Notice {
                error: false,
                ..Notice::error(words::nothing_to_move(&change.title))
            };
            // There is nothing left to decide about.
            let over = CalendarCommand::LetGo {
                id: change.id,
                knows: both(change),
                with: change.needed_by.clone(),
            };
            self.effects.push(Effect::TellInTurn(notice, Some(over)));
            return true;
        }
        let again = match change.stands {
            Stands::Failed(_) | Stands::Asks(Asks::ChangedElsewhere | Asks::WasItDone) => {
                Some(("Try again", Offer::GoOnWith(Box::new(change.clone()))))
            }
            // Nothing the user could do would make it another answer.
            Stands::Asks(Asks::WouldComeBack) => None,
            Stands::Asks(_) | Stands::OnItsWay { .. } => return false,
        };
        let route = Route::of(moved, &self.data);
        let text = words::not_moved(&change.title, change.stands, moved, &route);
        let effect = match (again, shows(change)) {
            (Some(again), Some(show)) => {
                let notice = Notice {
                    offer: Some(again),
                    ..Notice::error(text)
                };
                Effect::TellBoth(notice, show)
            }
            (again, show) => {
                let notice = Notice {
                    offer: again.or(show),
                    ..Notice::error(text)
                };
                Effect::TellInTurn(notice, None)
            }
        };
        self.effects.push(effect);
        true
    }

    /// The title of a change that waits; `None` once it doesn't.
    fn title_of(&self, id: ItemChangeId) -> Option<&str> {
        let change = self.waiting.iter().find(|one| one.id == id);
        change.map(|one| one.title.as_str())
    }

    /// The mails the user wanted could not be written.
    fn not_mailed(&mut self, id: i64) {
        let left = self.after.iter().find(|one| one.id == id);
        let title = left.map_or("", |one| one.title.as_str());
        let held = left.and_then(|one| one.held.clone());
        // The same again: what the user agreed to counts still.
        let again = match (self.mailed.get(&id), held) {
            (Some((command, _)), _) => Offer::Send(Command::Calendar(command.clone())),
            (None, Some(held)) => Offer::Send(Command::Calendar(tell_held(id, held))),
            (None, None) => tell_by_mail(id),
        };
        self.effects.push(Effect::Tell(Notice {
            offer: Some(("Try again", again)),
            ..Notice::error(words::not_written(title))
        }));
    }

    /// They were not sent, as people the user always encrypts to would get them readable: that needs a yes of its own.
    fn would_go_readable(&mut self, id: i64, marked: &Marked) {
        let window = self.mailed.get(&id).and_then(|(_, window)| *window);
        self.show(Open::Readable {
            id,
            marked: marked.clone(),
            window,
        });
    }

    /// What is left once changes were made. Whether people were told is asked at the event, which keeps a sign; a toast leads there.
    fn left_after(&mut self, after: &[After]) {
        after.clone_into(&mut self.after);
        let is_left = |id: i64| after.iter().any(|one| one.id == id);
        self.mailed.retain(|id, _| is_left(*id));
        self.later
            .retain(|open| !matches!(open, Open::Readable { id, .. } if !is_left(*id)));
        self.later.retain_mut(|open| match open {
            Open::Since(one) => is_news(after, one),
            _ => true,
        });
        if let Some(Open::Since(one)) = &mut self.open
            && !is_news(after, one)
        {
            self.close();
            self.show_next();
        }
        self.tell_of_people(after);
        for one in after {
            let effect = match since_cut::what(one) {
                since_cut::What::Unsure => Effect::LookOver(Box::new(one.clone())),
                // It would be kept for ever, as nobody can read it.
                since_cut::What::Nothing if since_cut::is_kept_for_nothing(one) => {
                    Effect::Send(CalendarCommand::SeenCut { id: one.id })
                }
                _ => continue,
            };
            if self.looked_over.insert(one.id) {
                self.effects.push(effect);
            }
        }
    }

    /// Who was told, and whether the server has what was wished: each is said once.
    fn tell_of_people(&mut self, after: &[After]) {
        // One that is asked again after an Undo is said by its notice, and one that is over comes back with another number.
        for one in after {
            if self.said.contains(&one.id) {
                // Whether the others know was answered meanwhile.
                self.tell_kept_otherwise(one);
                continue;
            }
            let is_new = self.began.is_none_or(|began| one.at >= began);
            let otherwise = words::files_left(one)
                .or_else(|| (!one.is_as_wished).then(|| words::not_as_wished(one)));
            let said = words::not_told(one).into_iter().chain(otherwise);
            // They are done with together.
            let said: Vec<String> = said.collect();
            if one.is_doubtful() {
                let offer = match &one.key {
                    // It has its sign.
                    Some(_) if !is_new => continue,
                    Some((key, day)) => Some(("Show", Offer::ShowEvent(key.clone(), *day))),
                    // There is nothing to show: this is the only place it can be asked in, also at the next start.
                    None if one.can_mail => Some(("Send it by mail", tell_by_mail(one.id))),
                    None => None,
                };
                let unsure = words::not_sure(words::Told::of(one), &one.title);
                let notice = Notice {
                    // Of a move the two servers can differ, and there is room for one toast.
                    text: [Some(unsure), words::missed(one), words::files_left(one)]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" "),
                    offer,
                    error: false,
                    undoable: false,
                };
                self.effects.push(Effect::TellInTurn(notice, None));
            } else if !said.is_empty() {
                // What the server has of it is seen at the event.
                let there = one.key.as_ref().filter(|_| !one.is_as_wished);
                let notice = Notice {
                    text: said.join(" "),
                    offer: there.map(|there| leads_there(one, there)),
                    error: false,
                    undoable: false,
                };
                // It is done with when the user has seen it, not before.
                let seen = CalendarCommand::Seen { id: one.id };
                self.effects.push(Effect::TellInTurn(notice, Some(seen)));
                self.kept_otherwise.insert(one.id);
            } else if let (Some(text), Some(held)) = (words::held_back(one), &one.held) {
                let agreed = Command::Calendar(tell_held(one.id, held.clone()));
                let notice = Notice {
                    text,
                    offer: Some((words::SEND_ANYWAY, Offer::Send(agreed))),
                    error: false,
                    undoable: false,
                };
                // Nothing in the grid says it, so it comes again at each start until the user decided.
                self.effects.push(Effect::TellInTurn(notice, None));
            } else {
                continue;
            }
            self.said.insert(one.id);
        }
    }

    /// The server keeps something in another way than it was wished. While it is asked who was told, that comes first.
    fn tell_kept_otherwise(&mut self, one: &After) {
        // What became of its files was said with the doubt.
        if one.is_as_wished
            || one.is_doubtful()
            || words::files_left(one).is_some()
            || !self.kept_otherwise.insert(one.id)
        {
            return;
        }
        let notice = Notice {
            text: words::not_as_wished(one),
            offer: one.key.as_ref().map(|there| leads_there(one, there)),
            error: false,
            undoable: false,
        };
        let seen = CalendarCommand::Seen { id: one.id };
        self.effects.push(Effect::TellInTurn(notice, Some(seen)));
    }

    /// Why nothing was done; false when nobody waits for that.
    fn cannot(&mut self, request: u64, why: Cannot) -> bool {
        let Some(asked) = self.answered(request) else {
            return false;
        };
        // Whoever deletes an invitation declines it.
        if let (Cannot::Decline, Some(Act::Delete { key, .. })) = (why, asked.wish.act()) {
            let mut asked = asked.clone();
            asked.wish = Wish::Act(Act::Answer {
                key: key.clone(),
                reply: Reply::new(Answer::Declined),
            });
            asked.about.doing = Doing::Answer(Answer::Declined, String::new());
            self.again(asked);
            return true;
        }
        // Its window says it where it has to be put right.
        if let (Cannot::Unfinished(_), Some(form)) = (why, asked.wish.form()) {
            self.effects.push(Effect::FormStays(form, Some(why)));
            self.over();
            return true;
        }
        let is_move = matches!(asked.wish.act(), Some(Act::Move { .. }))
            || matches!(asked.about.doing, Doing::Move { .. });
        let calendar = self.name_of(asked.about.calendar);
        let kind = if is_move {
            What::Move
        } else if is_series(None, asked.agreed) {
            What::Series
        } else {
            What::Single
        };
        let (title, is_later) = (
            &asked.about.title,
            asked.agreed.which == Some(Which::ThisAndLater),
        );
        let text = match why {
            Cannot::NotOffered if is_later => words::NOT_FROM_HERE.to_owned(),
            Cannot::Refused(_) if matches!(asked.wish.act(), Some(Act::Delete { .. })) => {
                words::not_cancelled(title)
            }
            Cannot::Refused(why) if !is_move => {
                let provider = words::provider(self.kind_at(asked.about.calendar));
                words::not_saved(title, why, provider)
            }
            why => words::cannot(why, title, &calendar, kind),
        };
        if matches!(asked.wish.act(), Some(Act::Make { .. })) && asked.window.is_none() {
            self.effects.push(Effect::NotMade(text));
        } else {
            self.effects.push(Effect::Tell(Notice {
                offer: self.copy_instead(&asked, why),
                ..Notice::error(text)
            }));
            self.nothing_came(&asked);
        }
        self.over();
        true
    }

    /// What can only be read can be copied, where all of it can be read.
    fn copy_instead(&self, asked: &Asked, why: Cannot) -> Option<(&'static str, Offer)> {
        let act = asked.wish.act().filter(|act| {
            why == Cannot::NotNow(NotNow::ReadOnly) && !matches!(act, Act::Copy { .. })
        })?;
        let key = act.key()?.clone();
        let from = self.calendar(asked.about.calendar)?;
        self.for_new_events().filter(|_| from.rights.see_details)?;
        let title = asked.about.title.clone();
        Some((words::COPY, Offer::CopyEvent { key, title }))
    }

    /// Another time is the organiser's to say, and they take proposals: it goes back to its place, and the panel opens with that time.
    /// False when nobody waits for that.
    fn can_propose(
        &mut self,
        request: u64,
        (start, end): (Timestamp, Timestamp),
        wanted: (Timestamp, Timestamp),
        organiser: &str,
    ) -> bool {
        let Some(asked) = self.answered(request) else {
            return false;
        };
        self.nothing_came(&asked);
        if let Some(Act::Shift { key, .. }) = asked.wish.act() {
            self.effects.push(Effect::Propose(Box::new(OfCalendar {
                key: key.clone(),
                start,
                end,
                wanted: Some(wanted),
                change: About {
                    doing: Doing::Propose(organiser.to_owned()),
                    dropped: None,
                    ..asked.about.clone()
                },
                window: asked.window,
            })));
        }
        self.over();
        true
    }

    /// The change this answers: the first of the queue. Any other number is an older one's.
    fn answered(&self, request: u64) -> Option<Asked> {
        self.queue
            .front()
            .filter(|asked| asked.request == request)
            .cloned()
    }

    fn nothing_came(&mut self, asked: &Asked) {
        if let (Doing::Propose(_), Some(Act::Answer { key, .. })) =
            (&asked.about.doing, asked.wish.act())
        {
            self.effects.push(Effect::ProposalStays(key.clone()));
        }
        if let Some(window) = asked.window {
            // Nothing of it is held in the calendar.
            self.effects.push(Effect::WindowStays(window));
            return;
        }
        match &asked.wish {
            Wish::Act(Act::Shift { .. } | Act::Move { .. }) => self.effects.push(Effect::PutBack),
            Wish::Act(Act::Make { .. }) => self.effects.push(Effect::Made(false)),
            Wish::Form(form) | Wish::Of(form, _) => {
                self.effects.push(Effect::FormStays(*form, None));
            }
            Wish::Act(_) => {}
        }
    }

    /// The form was closed or thrown away: nothing is sent of it any more, and nothing asked about it. What was asked for its event without
    /// a question goes on all the same, with its toast and Undo, and what is asked about that from now on is asked in the calendar.
    fn form_ended(&mut self, form: FormId) {
        let questions = self.open.iter().chain(&self.later);
        let asked_about: Vec<u64> = questions
            .filter_map(|open| match open {
                Open::Act { asked, .. } => Some(asked.request),
                _ => None,
            })
            .collect();
        for asked in &mut self.queue {
            if let Wish::Of(of, act) = &asked.wish
                && *of == form
                && !asked_about.contains(&asked.request)
            {
                asked.wish = Wish::Act(act.clone());
            }
        }
        let is_first = self
            .queue
            .front()
            .is_some_and(|asked| asked.wish.form() == Some(form));
        self.queue.retain(|asked| asked.wish.form() != Some(form));
        let is_of_it = |open: &Open| matches!(open, Open::Act { asked, .. } if asked.wish.form() == Some(form));
        self.later.retain(|open| !is_of_it(open));
        if self.open.as_ref().is_some_and(is_of_it) {
            self.close();
        }
        if is_first {
            self.send_first();
            self.show_next();
        }
    }

    fn done(
        &mut self,
        asked: &Asked,
        step: i64,
        until: Option<Timestamp>,
        (tells, message): (usize, Option<Offer>),
        now: Timestamp,
    ) {
        match &asked.wish {
            Wish::Act(Act::Shift { .. } | Act::Move { .. }) if asked.window.is_none() => {
                self.effects.push(Effect::Landed);
            }
            Wish::Act(Act::Make { .. }) => self.effects.push(Effect::Made(true)),
            // It stays open, and can be written on.
            Wish::Of(form, _) => self.effects.push(Effect::FormStays(*form, None)),
            Wish::Act(_) | Wish::Form(_) => {}
        }
        let silent = matches!(asked.agreed.tells, Some((TellingChoice::Nobody, _)));
        let mut about = asked.about.clone();
        if let Doing::Move { series, .. } = &mut about.doing {
            *series = asked.agreed.which == Some(Which::All) || *series;
        }
        // A toast that still counts goes: only one is there, and what it could take back is in the past now.
        if let Some(before) = self.counting.take() {
            self.effects.push(Effect::CountOver(before.step));
        }
        let Some(until) = until else {
            let text = words::done(&about.doing, &about.title, tells, silent, None);
            self.effects.push(Effect::Tell(Notice {
                text,
                offer: message.map(|message| (words::ADD_MESSAGE, message)),
                error: false,
                undoable: false,
            }));
            return;
        };
        self.counting = Some(Counting {
            step,
            until,
            about,
            tells,
            silent,
            message,
            said: u64::MAX,
        });
        self.count(now, true);
    }

    /// A second went by.
    pub(crate) fn tick(&mut self, now: Timestamp) {
        if let Some(counting) = self.counting.take_if(|counting| counting.until <= now) {
            self.effects.push(Effect::CountOver(counting.step));
            self.past = Some((counting.step, counting.about));
        }
        self.count(now, false);
    }

    fn count(&mut self, now: Timestamp, starts: bool) {
        let Some(counting) = &mut self.counting else {
            return;
        };
        let left = counting.until.unix_millis() - now.unix_millis();
        let seconds = u64::try_from(left).unwrap_or(0).div_ceil(1_000);
        if seconds == counting.said {
            return;
        }
        counting.said = seconds;
        let text = words::done(
            &counting.about.doing,
            &counting.about.title,
            counting.tells,
            counting.silent,
            Some(seconds),
        );
        let undo = CalendarCommand::Undo {
            step: counting.step,
        };
        self.effects.push(Effect::Count {
            step: counting.step,
            notice: Notice {
                text,
                offer: Some(("Undo", Offer::Send(Command::Calendar(undo)))),
                error: false,
                undoable: true,
            },
            second: counting
                .message
                .clone()
                .map(|message| (words::ADD_MESSAGE, message)),
            starts,
        });
    }

    /// A mail to those who are told of another time, from the account the meeting is in.
    fn message(&self, about: &About, whom: &[Mailbox]) -> Option<Offer> {
        let to: Vec<_> = whom.iter().filter_map(recipient).collect();
        if to.is_empty() || !matches!(about.doing, Doing::Time(_)) {
            return None;
        }
        Some(Offer::WriteTo {
            account: self.calendar(about.calendar)?.account,
            to,
            subject: Subject::new(&about.title),
        })
    }

    fn tell_error(&mut self, text: String) {
        self.effects.push(Effect::Tell(Notice::error(text)));
    }

    fn stopped(&mut self, change: &WaitingChange) {
        let kind = self.kind_of(change.account);
        if calendars_view::is_of_calendar(change) {
            let again = Offer::Send(Command::Calendar(calendars_view::again(change)));
            self.effects.push(Effect::TellInTurn(
                Notice {
                    offer: Some(("Try again", again)),
                    ..Notice::error(calendars_text::not_changed(change, words::provider(kind)))
                },
                None,
            ));
            return;
        }
        if let Some(moved) = &change.moved
            && self.move_stopped(change, moved)
        {
            return;
        }
        match change.stands {
            Stands::Failed(why) => {
                let text = match change.deed {
                    Deed::Delete | Deed::DeleteLater if why == WhyNot::NotSeen => {
                        words::unsure_cancelled(&change.title)
                    }
                    Deed::Delete | Deed::DeleteLater => words::not_cancelled(&change.title),
                    _ => words::not_saved(&change.title, why, words::provider(kind)),
                };
                self.effects.push(Effect::TellInTurn(
                    Notice {
                        text,
                        // The time that was proposed doesn't come back.
                        offer: (why != WhyNot::ProposalPassed).then(|| {
                            let again = CalendarCommand::TryAgain { id: change.id };
                            ("Try again", Offer::Send(Command::Calendar(again)))
                        }),
                        error: true,
                        undoable: false,
                    },
                    None,
                ));
            }
            Stands::Asks(Asks::WhoTells { .. } | Asks::WouldTell) if self.open.is_none() => {
                self.show(Open::Stopped(Box::new(change.clone()), None));
            }
            Stands::Asks(Asks::LosesSomething | Asks::WholeSeries) => {
                self.go_on_with(change, None);
            }
            // The event keeps its sign, and its notice says what can be done (`EventDetails`).
            Stands::Asks(_) | Stands::OnItsWay { .. } => {}
        }
    }

    // ----- Names -----

    fn kind_of(&self, account: AccountId) -> AccountKind {
        self.data
            .account(account)
            .map_or(AccountKind::MailServer, |account| account.kind)
    }

    fn calendar(&self, id: Option<CalendarId>) -> Option<&ListedCalendar> {
        let id = id?;
        self.calendars.iter().find(|calendar| calendar.id == id)
    }

    /// The calendar a new event goes to by itself.
    fn for_new_events(&self) -> Option<CalendarId> {
        let one = self.calendars.iter().find(|one| one.offers.is_for_new);
        one.map(|one| one.id)
    }

    /// "Work · Calendar".
    pub(crate) fn name_of(&self, id: Option<CalendarId>) -> String {
        self.calendar(id).map_or_else(String::new, |calendar| {
            format!("{} · {}", self.data.name(calendar.account), calendar.name)
        })
    }

    fn kind_at(&self, id: Option<CalendarId>) -> AccountKind {
        self.calendar(id)
            .map_or(AccountKind::MailServer, |calendar| {
                self.kind_of(calendar.account)
            })
    }

    // ----- What is drawn -----

    /// The question that is open.
    pub(crate) fn face(&self, calendar: &Calendar) -> Face {
        let mut face = self.open_face(calendar);
        if let Some(window) = self.owner_window() {
            face.owner = name_of_window(window);
        }
        face
    }

    fn open_face(&self, calendar: &Calendar) -> Face {
        match &self.open {
            None => Face::default(),
            Some(Open::Act {
                asked,
                question,
                was_changed,
            }) => {
                let mut face = self.question(asked, question, calendar);
                face.row = asked.about.row;
                if let Some(form) = asked.wish.form() {
                    face.owner = form.to_string();
                }
                // Something came to it since the user answered: what stands there now is agreed to by nobody yet, least of all by a second
                // press of the same key.
                if *was_changed || was_answered(question, asked.agreed) {
                    face.focused = "back";
                }
                if *was_changed {
                    face.notice = if is_series(Some(question), asked.agreed) {
                        words::SERIES_CHANGED
                    } else {
                        words::MEETING_CHANGED
                    };
                }
                face
            }
            Some(Open::Heard(change, CalendarCommand::LetGo { .. }, _)) => let_go(change),
            Some(Open::Heard(change, ..)) => second_mail(change.guests),
            Some(Open::GoesWith(change, ..)) => goes_with(change),
            Some(Open::Since(after)) => {
                since_cut::face(after, self.kind_of(after.account), calendar)
            }
            Some(Open::Readable { marked, .. }) => Face {
                kind: "dialog",
                size: "small",
                title: words::WITHOUT_ENCRYPTION.to_owned(),
                words: vec![words::would_be_readable(marked)],
                act: words::SEND_ANYWAY,
                back: words::DONT_SEND,
                tone: "negative",
                focused: "back",
                ..Face::default()
            },
            Some(Open::Stopped(change, _)) => {
                let cancels = matches!(change.deed, Deed::Delete | Deed::DeleteLater);
                match change.stands {
                    Stands::Asks(Asks::WouldTell) => would_tell(change.deed),
                    // `None`: it can be either of two accounts, so there is none that something could be kept for.
                    Stands::Asks(Asks::WhoTells { account: None, .. }) => Face {
                        remember: String::new(),
                        ..self.who(change.account, change.guests, cancels, &Doing::Change)
                    },
                    Stands::Asks(Asks::WhoTells {
                        account: Some(account),
                        ..
                    }) => self.who(account, change.guests, cancels, &Doing::Change),
                    _ => Face::default(),
                }
            }
        }
    }

    #[allow(clippy::too_many_lines, reason = "one question after the other")]
    fn question(&self, asked: &Asked, question: &Question, calendar: &Calendar) -> Face {
        let about = &asked.about;
        let title = words::quoted(&about.title);
        match question {
            Question::Which { one, later, series } => {
                which(about, (*one, *later), Some(series), calendar)
            }
            Question::Cancel {
                guests,
                with_message,
            } => Face {
                kind: "dialog",
                size: "small",
                title: match about.day.filter(|_| asked.names_day) {
                    Some(day) => {
                        format!("Cancel {title} on {}?", words::short_day(day, calendar))
                    }
                    None => format!("Cancel {title}?"),
                },
                words: vec![format!(
                    "{} {} told, and it leaves their calendars.",
                    words::people(*guests),
                    if *guests == 1 { "is" } else { "are" }
                )],
                message_label: if *with_message {
                    "Message (optional)"
                } else {
                    ""
                },
                message: match asked.wish.act() {
                    Some(Act::Delete { note, .. }) => note.clone(),
                    _ => String::new(),
                },
                act: "Cancel the meeting",
                tone: "negative",
                back: "Keep it",
                focused: if *with_message { "message" } else { "back" },
                ..Face::default()
            },
            Question::WhoTells { guests, account } => {
                let cancels = matches!(asked.wish.act(), Some(Act::Delete { .. }));
                self.who(*account, *guests, cancels, &about.doing)
            }
            Question::LaterLose(losses) => {
                let kind = self.kind_at(about.calendar);
                let from = about
                    .day
                    .map_or_else(|| "this meeting".to_owned(), |day| calendar.long_date(day));
                Face {
                    kind: "dialog",
                    size: "large",
                    title: "Change this one and all later ones?".to_owned(),
                    words: vec![format!(
                        "{} can't do this inside one series. my-mail ends the old one before {from} and starts a new one that day. This doesn't come along:",
                        words::provider(kind)
                    )],
                    lines: words::cut_lines(losses, kind, calendar),
                    act: "Change them",
                    other: "Change only this one",
                    ..Face::default()
                }
            }
            Question::SeriesLoses(losses) => Face {
                kind: "dialog",
                size: "large",
                title: "Change the whole series?".to_owned(),
                words: vec!["When the time of a series or how it repeats changes, Microsoft sets all its meetings back to the same. This goes:".to_owned()],
                lines: words::whole_lines(losses, calendar),
                act: "Change them",
                ..Face::default()
            },
            // Only the whole series can be meant any more: the menu has that one line.
            Question::WholeSeries => which(about, (false, false), None, calendar),
            Question::Move {
                is_made_anew,
                mails,
                is_silent,
                losses,
            } => {
                let mails = (*mails, *is_silent);
                self.moves(asked, *is_made_anew, mails, losses, calendar)
            }
            Question::CopyNotPrivate => Face {
                kind: "dialog",
                size: "small",
                title: match &about.doing {
                    Doing::Copy(to) => format!("Copy {title} to {to}?"),
                    _ => format!("Copy {title}?"),
                },
                lines: vec![words::not_private()],
                act: "Copy anyway",
                focused: "back",
                ..Face::default()
            },
            Question::SecondMail { guests, .. } => second_mail(*guests),
            // Nothing brings them back, so the way back has the keyboard.
            Question::GoesWith { others } => Face {
                kind: "dialog",
                size: "small",
                title: "Change the whole series?".to_owned(),
                words: vec![words::cannot_come_along(*others)],
                act: "Go on",
                tone: "negative",
                focused: "back",
                ..Face::default()
            },
        }
    }

    fn moves(
        &self,
        asked: &Asked,
        anew: bool,
        (mails, is_silent): (MoveMails, bool),
        losses: &MoveLosses,
        calendar: &Calendar,
    ) -> Face {
        let about = &asked.about;
        let to = match asked.wish.act() {
            Some(Act::Move { to, .. }) => Some(*to),
            // One that stopped, and goes on.
            Some(Act::GoOn { id }) => {
                let change = self.waiting.iter().find(|one| one.id == *id);
                let moved = change.and_then(|change| change.moved.as_ref());
                moved.and_then(|moved| Some(moved.to.as_ref()?.calendar))
            }
            _ => None,
        };
        let Some(to) = to else {
            return Face::default();
        };
        let (from, target) = (self.calendar(about.calendar), self.calendar(Some(to)));
        let kind = self.kind_at(about.calendar);
        let series = matches!(about.doing, Doing::Move { series: true, .. });
        let mut said = Vec::new();
        if anew {
            let another = from
                .zip(target)
                .filter(|(from, to)| from.account != to.account);
            said.push(match another {
                Some((_, to)) => format!(
                    "{} is another account. my-mail makes it anew there and deletes it here.",
                    self.data.name(to.account)
                ),
                None => format!(
                    "{} can't move an event from one calendar to another. my-mail makes it anew there and deletes it here.",
                    words::provider(kind)
                ),
            });
        }
        if !losses.is_empty() {
            said.push("This doesn't come along:".to_owned());
        }
        Face {
            kind: "dialog",
            size: "large",
            title: format!(
                "Move {}{} to {}?",
                if series { "the series " } else { "" },
                words::quoted(&about.title),
                self.name_of(Some(to))
            ),
            words: said,
            lines: words::move_lines(mails, is_silent, losses, kind, calendar),
            act: if !is_silent && mails.two + mails.only_cancelled > 0 {
                "Move and tell them"
            } else {
                "Move"
            },
            ..Face::default()
        }
    }

    /// The two ways to go on where the server leaves it open.
    fn ways(&self, account: AccountId, guests: usize, cancels: bool, doing: &Doing) -> Vec<Card> {
        let address = self
            .data
            .account(account)
            .map_or_else(String::new, |account| account.address.clone());
        let (who, get) = (
            words::people(guests),
            if guests == 1 { "gets" } else { "get" },
        );
        let card = |id, title, words| Card { id, title, words };
        match doing {
            Doing::Answer(_, organiser) | Doing::Propose(organiser) => vec![
                card(
                    BY_MAIL,
                    "Answer by mail from my-mail",
                    format!("{organiser} gets your answer."),
                ),
                card(
                    NOBODY,
                    "Save my answer without telling anybody",
                    format!("{organiser} doesn't hear of it."),
                ),
            ],
            _ if cancels => vec![
                card(
                    BY_MAIL,
                    "Tell them by mail from my-mail",
                    format!("{who} {get} a mail that it is cancelled."),
                ),
                card(
                    NOBODY,
                    "Cancel without telling anybody",
                    "It stays in the others' calendars.".to_owned(),
                ),
            ],
            Doing::Make(_) => vec![
                card(
                    BY_MAIL,
                    "Invite by mail from my-mail",
                    format!("{who} {get} a mail from {address}."),
                ),
                card(
                    NOBODY,
                    "Save without telling anybody",
                    "It is only in your calendar. You can still invite them later.".to_owned(),
                ),
            ],
            Doing::Move { .. } => vec![
                card(
                    BY_MAIL,
                    "Tell them by mail from my-mail",
                    format!("{who} {get} a mail from {address}."),
                ),
                card(
                    NOBODY,
                    "Save without telling anybody",
                    "It stays in the others' calendars.".to_owned(),
                ),
            ],
            _ => vec![
                card(
                    BY_MAIL,
                    "Tell them by mail from my-mail",
                    format!("{who} {get} a mail from {address}."),
                ),
                card(
                    NOBODY,
                    "Save without telling anybody",
                    "The others keep the old time until you tell them.".to_owned(),
                ),
            ],
        }
    }

    /// "Who should tell the others?"
    fn who(&self, account: AccountId, guests: usize, cancels: bool, doing: &Doing) -> Face {
        let cards = self.ways(account, guests, cancels, doing);
        Face {
            kind: "dialog",
            size: "large",
            title: "Who should tell the others?".to_owned(),
            words: vec![
                "This server doesn't say who sends the invitations: it or my-mail.".to_owned(),
            ],
            cards,
            card: match self.card {
                None => "",
                Some(TellingChoice::ByMail) => BY_MAIL,
                Some(TellingChoice::Nobody) => NOBODY,
            },
            remark: if matches!(doing, Doing::Make(_)) {
                ""
            } else {
                "If the server writes to people by itself, they may hear of this from it as well."
            },
            remember: format!("Always do this for {}", self.data.name(account)),
            remembered: self.remembered,
            act: "Continue",
            can_act: self.card.is_some(),
            act_note: if self.card.is_none() {
                "Choose one first"
            } else {
                ""
            },
            focused: "cards",
            ..Face::default()
        }
    }
}

/// Whether it is about more than one meeting: it was asked which of them, or is now.
const fn is_series(question: Option<&Question>, agreed: Agreed) -> bool {
    let asks = matches!(
        question,
        Some(
            Question::Which { .. }
                | Question::LaterLose(_)
                | Question::SeriesLoses(_)
                | Question::WholeSeries
                | Question::GoesWith { .. }
        )
    );
    asks || agreed.which.is_some()
}

/// Whether the user said yes to a question of this kind already.
fn was_answered(question: &Question, agreed: Agreed) -> bool {
    match question {
        Question::Which { .. } => false,
        Question::WholeSeries => agreed.which == Some(Which::All),
        Question::Cancel { .. } => agreed.cancels,
        Question::WhoTells { .. } => agreed.tells.is_some(),
        Question::LaterLose(_)
        | Question::SeriesLoses(_)
        | Question::Move { .. }
        | Question::CopyNotPrivate => agreed.losses,
        Question::SecondMail { .. } => agreed.knows != ToldGuests::default(),
        Question::GoesWith { .. } => agreed.goes_with,
    }
}

/// The guests got mail of it already, as far as was told, now and before.
const fn both(change: &WaitingChange) -> ToldGuests {
    ToldGuests {
        invited: change.told.invited || change.told_before.invited,
        called_off: change.told.called_off || change.told_before.called_off,
    }
}

/// The way to the event of a change, with all that is said over it.
fn shows(change: &WaitingChange) -> Option<(&'static str, Offer)> {
    let key = change.key.clone()?;
    Some(("Show", Offer::EventWindow(key)))
}

/// The way to an event after a change of it.
fn leads_there(after: &After, (key, day): &(Key, Day)) -> (&'static str, Offer) {
    match after.call {
        ItemCall::Move(_) => ("Open", Offer::EventWindow(key.clone())),
        _ => ("Show", Offer::ShowEvent(key.clone(), *day)),
    }
}

/// The same command, by somebody who knows what the guests may have got.
fn knowing(command: CalendarCommand, told: ToldGuests) -> CalendarCommand {
    match command {
        CalendarCommand::LetGo { id, with, .. } => CalendarCommand::LetGo {
            id,
            knows: told,
            with,
        },
        CalendarCommand::Decide { id, decision, .. } => CalendarCommand::Decide {
            id,
            decision,
            knows: told,
        },
        other => other,
    }
}

/// Others go too when this change is let go. Nothing brings them back, so the way back has the keyboard.
fn goes_with(change: &WaitingChange) -> Face {
    let (title, said, act) = words::goes_with(change);
    Face {
        kind: "dialog",
        size: "small",
        title,
        words: if said.is_empty() {
            Vec::new()
        } else {
            vec![said]
        },
        act,
        tone: "negative",
        focused: "back",
        ..Face::default()
    }
}

fn second_mail(guests: usize) -> Face {
    Face {
        kind: "dialog",
        size: "small",
        title: format!("The {} may get a second invitation.", words::people(guests)),
        act: "Go on",
        ..Face::default()
    }
}

/// The server tells people of it now, and that was not said before.
fn would_tell(deed: Deed) -> Face {
    Face {
        kind: "dialog",
        size: "small",
        title: "The server may tell the others".to_owned(),
        words: vec![
            "This server now says that it writes to people itself, and it has this meeting already. If the change is saved, the others may hear of it. Nothing was changed yet."
                .to_owned(),
        ],
        act: words::and_tell_them(deed),
        focused: "back",
        ..Face::default()
    }
}

/// The later meetings are let go, and the guests may know of them.
fn let_go(change: &WaitingChange) -> Face {
    Face {
        kind: "dialog",
        title: if change.moved.is_some() {
            words::may_have_mail(change.guests)
        } else {
            format!(
                "The {} may have got an invitation for the later meetings, and the old ones may have been called off. Nothing has changed in your calendar.",
                words::people(change.guests)
            )
        },
        act: "Got it",
        ..Face::default()
    }
}

/// "Which ones do you want to change?"
fn which(
    about: &About,
    (one, later): (bool, bool),
    series: Option<&EventRecord>,
    calendar: &Calendar,
) -> Face {
    let day = |day: Day| calendar.long_date(day);
    let mut choices = Vec::new();
    if one {
        choices.push(Choice {
            id: "one",
            text: "Only this one".to_owned(),
            below: about.day.map_or_else(String::new, day),
            group: "1",
            ..Choice::default()
        });
    }
    if later {
        let from = about
            .day
            .map_or_else(String::new, |day| words::date(day, calendar));
        choices.push(Choice {
            id: "later",
            text: "This one and all later ones".to_owned(),
            below: format!("From {from} on; the earlier ones stay."),
            group: "1",
            ..Choice::default()
        });
    }
    choices.push(Choice {
        id: "all",
        text: "The whole series".to_owned(),
        below: series.map_or_else(String::new, |series| since(series, calendar)),
        group: "1",
        ..Choice::default()
    });
    let title = match &about.dropped {
        Some(to) => {
            choices.push(Choice {
                id: "back",
                text: "Leave it where it was".to_owned(),
                keys: "Esc",
                group: "2",
                ..Choice::default()
            });
            format!("Move which ones to {to}?")
        }
        None => "Which ones do you want to change?".to_owned(),
    };
    Face {
        kind: "which",
        dragged: about.dropped.is_some(),
        title,
        choices,
        ..Face::default()
    }
}

/// "Every second Tuesday since 6 October".
fn since(series: &EventRecord, calendar: &Calendar) -> String {
    use my_mail_core::calendar::{EventKind, EventTime};
    let EventKind::Series(rule) = &series.kind else {
        return String::new();
    };
    let first = match &series.time {
        EventTime::Timed { start, .. } => start.0.day(),
        EventTime::AllDay { first, .. } => *first,
    };
    format!(
        "{} since {}",
        words::repeats(rule, calendar),
        words::date(first, calendar)
    )
}

/// How many rows stand there before the rest is asked for.
pub(crate) fn more_rows(line: &Line) -> String {
    let count = line.days.len().max(line.people.len());
    if count > FEW {
        format!("Show all {count}")
    } else {
        String::new()
    }
}

#[cfg(test)]
#[path = "calendar_change_tests.rs"]
mod tests;
