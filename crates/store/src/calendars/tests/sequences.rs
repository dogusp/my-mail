//! Whatever happens to a change, and in whatever order, people are invited once, and nothing waits without an end. Every sequence of answers, failures, decisions,
//! losses and restarts up to [`LENGTH`] steps is gone through, for each kind of change that tells people.
//!
//! The server here is a blind one: what is asked as something new it does, however often. Only what is asked as something that may
//! have been done is looked for first. So the count of the invitations says whether the store ever took the one for the other.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use my_mail_model::{
    Answer, EventCall, EventDraft, EventKind, EventNews, EventOutcome, EventRecord, EventSaved,
    EventSeen, EventWish, EventWork, ItemChangeId, Kept, MoveCall, MoveOutcome, Moved, Reply,
    StoredEvent, Subject, Telling, Told,
};

use super::super::*;
use super::cases::break_files;
use super::world::{Kind, World, id, key, moment, record, time};

/// So many steps, before what is left is brought to its end, which takes some more. With 4 it went through too (24 December 2026). That
/// takes minutes, so it is for whoever changes how a change is asked for.
const LENGTH: usize = 3;
/// Later than everything: whatever waits for its time is due.
const LATE: i64 = 9_000;
const SECOND: &str = "\0second stage";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    New,
    Changed,
    Answered,
    Deleted,
    Cut,
    Moved,
}

/// What becomes of the call when the server is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    /// It does it, and says so.
    Done,
    /// The connection is lost, before or after it did it.
    Lost { is_done: bool },
    /// my-mail dies, before or after it did it.
    Died { is_done: bool },
    /// It answers with an error until the change is given up. The first time it did it, or never.
    GivenUp { is_done: bool },
    /// It says no, which proves nothing about an earlier time.
    Refused,
    /// It says that somebody changed the event meanwhile, or asks something else.
    Asks,
    /// It says that the event is not there.
    Gone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Ask(Then),
    /// The user has another call take its place.
    Replace,
    /// The same, with nothing kept of the event at hand.
    ReplaceWithoutWords,
    Retry,
    LetGo,
    Undo,
    Restart,
    /// The files with what is kept break.
    Break,
    /// The texts are gone from the database.
    Forget,
    /// The event is read from the server.
    Read,
    /// The user makes the change they had let go once more.
    Anew,
    /// Somebody deletes the event.
    EventGone,
    /// Its calendar is not there any more.
    CalendarGone,
}

/// What the server does not have any more, whatever it is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    All,
    NoEvent,
    NoCalendar,
}

const STEPS: [Step; 22] = [
    Step::Ask(Then::Done),
    Step::Ask(Then::Lost { is_done: false }),
    Step::Ask(Then::Lost { is_done: true }),
    Step::Ask(Then::Died { is_done: false }),
    Step::Ask(Then::Died { is_done: true }),
    Step::Ask(Then::GivenUp { is_done: false }),
    Step::Ask(Then::GivenUp { is_done: true }),
    Step::Ask(Then::Refused),
    Step::Ask(Then::Asks),
    Step::Ask(Then::Gone),
    Step::Replace,
    Step::ReplaceWithoutWords,
    Step::Retry,
    Step::LetGo,
    Step::Undo,
    Step::Restart,
    Step::Break,
    Step::Forget,
    Step::Read,
    Step::Anew,
    Step::EventGone,
    Step::CalendarGone,
];

/// What was ever handed out of a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HandedOut {
    Nothing,
    Something,
    /// The last that was heard of it is that a stage is over, and nothing of the next one was.
    TheStageBefore,
}

/// Whether another call took the place of the one of which something was handed out: its stages say nothing about this one's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plan {
    First,
    Another,
}

/// A change, the server it is asked of, and what is known to have been handed out.
struct Course {
    world: World,
    what: What,
    call: ItemCall,
    /// The server did what people hear of.
    is_done: bool,
    /// And what follows it, which is the second stage of a move.
    is_over: bool,
    invitations: u32,
    handed_out: HandedOut,
    plan: Plan,
    left: Left,
    /// The user took it back or let it go.
    is_dropped: bool,
    texts: u32,
}

impl Course {
    async fn new(what: What) -> Self {
        let mut world = World::new(Kind::Files).await;
        let call = call(&mut world, what);
        Self {
            world,
            what,
            call,
            is_done: false,
            is_over: false,
            invitations: 0,
            handed_out: HandedOut::Nothing,
            plan: Plan::First,
            left: Left::All,
            is_dropped: false,
            texts: 0,
        }
    }

    /// From the beginning, in the same database: with a time for Undo, or without.
    async fn begin(&mut self, is_held: bool) {
        let calendar = self.world.calendars[0].raw();
        let clean = self.world.store.step(move |db| {
            for table in ["item_changes", "handed_out", "item_notices", "events"] {
                db.run(&format!("DELETE FROM {table}"), [])?;
            }
            db.run(
                "UPDATE calendars SET remote_id = 'main', gone_since = NULL WHERE id = ?1",
                [calendar],
            )
        });
        clean.await.unwrap();
        self.world.store.drop_loose_contents().await.unwrap();
        (self.is_done, self.is_over, self.is_dropped) = (false, false, false);
        (self.handed_out, self.invitations) = (HandedOut::Nothing, 0);
        (self.plan, self.left) = (Plan::First, Left::All);
        if self.what != What::New {
            self.read().await;
        }
        let change = NewItemChange {
            account: self.world.account,
            call: self.call.clone(),
            kept: (self.what != What::New).then(|| self.kept()),
        };
        let until = is_held.then(|| moment(LATE - 1));
        let added = self.world.store.add_item_changes(vec![change], until);
        assert!(matches!(added.await.unwrap(), ItemsAdded::Step(_)));
    }

    /// A text that is a file, though it is small, and one that was never there before.
    fn kept(&mut self) -> Kept {
        self.texts += 1;
        Kept::new(format!("\0{}", self.texts))
    }

    /// What the server has of the event now.
    fn news(&mut self) -> Vec<EventNews> {
        let kept = self.kept();
        let said = |name: &str, set: &dyn Fn(&mut EventRecord)| {
            let kind = if self.what == What::Cut {
                let rule = my_mail_model::RepeatRule {
                    every: 1,
                    on: my_mail_model::RepeatOn::Days,
                    ends: my_mail_model::RepeatEnd::After(3),
                };
                EventKind::Series(my_mail_model::Repeats::By(rule))
            } else {
                EventKind::Single
            };
            let mut event = record(&id(name), "lunch", 10, kind);
            event.description = Some(my_mail_model::Description::Plain(String::new()));
            set(&mut event);
            EventNews::Event(Box::new(StoredEvent {
                event,
                kept: Some(kept.clone()),
                kept_with: None,
            }))
        };
        match self.what {
            _ if self.left != Left::All => vec![EventNews::Removed(id("lunch"))],
            What::New | What::Cut if self.is_done => vec![said("made", &|_| {})],
            What::New => Vec::new(),
            What::Changed if self.is_done => {
                vec![said("lunch", &|event| event.title = Subject::new("dinner"))]
            }
            What::Answered if self.is_done => {
                vec![said("lunch", &|event| {
                    event.answer = Some(Answer::Accepted);
                })]
            }
            What::Deleted if self.is_done => vec![EventNews::Removed(id("lunch"))],
            What::Moved if self.is_over => vec![EventNews::Removed(id("lunch"))],
            _ => vec![said("lunch", &|_| {})],
        }
    }

    async fn read(&mut self) {
        let news = self.news();
        let put = self
            .world
            .store
            .put_read_event(self.world.calendars[0], news);
        put.await.unwrap();
    }

    async fn waiting(&self) -> Option<WaitingItem> {
        let mut waiting = self.world.store.waiting_items().await.unwrap();
        assert!(waiting.len() < 2);
        waiting.pop()
    }

    /// The server does what it is asked for. What is asked as something new is not looked for.
    fn perform(&mut self, asked: &AskedItem) {
        let is_second = asked.kept.as_ref().map(Kept::as_str) == Some(SECOND);
        if is_second {
            self.is_over = true;
        } else if asked.last_at.is_none() || !self.is_done {
            self.is_done = true;
            self.invitations += 1;
        }
    }

    fn outcome(&mut self, asked: &AskedItem) -> ItemOutcome {
        let is_first_stage = asked.kept.as_ref().map(Kept::as_str) != Some(SECOND);
        if self.what == What::Moved {
            return ItemOutcome::Move(if is_first_stage {
                MoveOutcome::GoesOn(Kept::new(SECOND.to_owned()))
            } else {
                MoveOutcome::Done(Box::new(Moved {
                    here: self.news(),
                    there: Vec::new(),
                    told_here: Told::Nobody,
                    told_there: Told::Nobody,
                    is_as_wished: true,
                }))
            });
        }
        ItemOutcome::Event(EventOutcome::Done(EventSaved {
            news: self.news(),
            told: Told::Nobody,
            is_as_wished: true,
        }))
    }

    /// Hands the change out, when it is its turn. **What it is handed out as is the whole question.**
    async fn hand_out(&mut self) -> Option<(ItemChangeId, AskedItem)> {
        let store = self.world.store.clone();
        let due = store.items_to_ask(moment(LATE)).await.unwrap().pop()?;
        if due.has_to_be_planned {
            let plan = self.kept();
            store.plan_item_change(due.id, plan).await.unwrap();
        }
        let asked = store.ask_item_change(due.id, moment(LATE)).await.unwrap()?;
        let is_new = match self.handed_out {
            HandedOut::Nothing => true,
            HandedOut::Something => false,
            // Only as long as its words are those of that stage.
            HandedOut::TheStageBefore => {
                self.plan == Plan::First && asked.kept.as_ref().map(Kept::as_str) == Some(SECOND)
            }
        };
        assert_eq!(asked.last_at.is_none(), is_new, "asked as something new");
        assert_eq!(due.is_open, !is_new);
        self.handed_out = HandedOut::Something;
        Some((due.id, asked))
    }

    async fn ask(&mut self, then: Then) {
        let then = match then {
            _ if self.left == Left::All => then,
            Then::Done => Then::Gone,
            Then::Lost { .. } => Then::Lost { is_done: false },
            Then::Died { .. } => Then::Died { is_done: false },
            Then::GivenUp { .. } => Then::GivenUp { is_done: false },
            Then::Refused | Then::Asks | Then::Gone => then,
        };
        let store = self.world.store.clone();
        let mut rounds = 0;
        while let Some((change, asked)) = self.hand_out().await {
            let is_done = match then {
                Then::Done => true,
                Then::Lost { is_done } | Then::Died { is_done } => is_done,
                Then::GivenUp { is_done } => is_done && rounds == 0,
                Then::Refused | Then::Asks | Then::Gone => false,
            };
            if is_done {
                self.perform(&asked);
            }
            match then {
                Then::Done => {
                    let outcome = self.outcome(&asked);
                    let end = store.item_change_done(change, outcome, None, moment(LATE));
                    if end.await.unwrap() == ItemEnd::GoesOn {
                        self.handed_out = HandedOut::TheStageBefore;
                    }
                }
                Then::Lost { .. } => {
                    let again = store.item_change_again(change, moment(0), None, false);
                    assert_eq!(again.await.unwrap(), Some(ItemState::Ready));
                }
                Then::Died { .. } => {
                    let after = store.item_changes_after_start(self.world.account);
                    assert_eq!(after.await.unwrap(), 1);
                }
                Then::GivenUp { .. } => {
                    rounds += 1;
                    let why = Some("500".to_owned());
                    let again = store.item_change_again(change, moment(0), why, true);
                    if again.await.unwrap() == Some(ItemState::Ready) {
                        assert!(rounds < MOST_TRIES);
                        continue;
                    }
                }
                Then::Refused => {
                    let failed = store.item_change_failed(change, "refused".to_owned());
                    failed.await.unwrap();
                }
                Then::Asks | Then::Gone if self.what == What::New => {
                    let question = store.item_change_question(change, "which".to_owned());
                    question.await.unwrap();
                }
                Then::Asks => {
                    let news = self.news();
                    let outcome = if self.what == What::Moved {
                        ItemOutcome::Move(MoveOutcome::ChangedElsewhere(news))
                    } else {
                        ItemOutcome::Event(EventOutcome::ChangedElsewhere(news))
                    };
                    let end = store.item_change_done(change, outcome, None, moment(LATE));
                    assert_eq!(end.await.unwrap(), ItemEnd::Question);
                }
                Then::Gone => {
                    // To a deletion that is as good as done.
                    self.is_done |= self.what == What::Deleted;
                    let outcome = if self.what == What::Moved {
                        ItemOutcome::Move(MoveOutcome::Gone)
                    } else {
                        ItemOutcome::Event(EventOutcome::Gone)
                    };
                    let end = store.item_change_done(change, outcome, None, moment(LATE));
                    end.await.unwrap();
                }
            }
            break;
        }
    }

    async fn replace(&mut self, has_words: bool) {
        let Some(one) = self.waiting().await else {
            return;
        };
        let has_words = has_words && self.what != What::New;
        let kept = has_words.then(|| self.kept());
        let store = self.world.store.clone();
        let is_replaced = store.replace_item_change(one.id, self.call.clone(), kept);
        let is_stopped = matches!(one.state, ItemState::Question | ItemState::Failed);
        assert_eq!(is_replaced.await.unwrap(), is_stopped);
        if is_stopped && self.handed_out != HandedOut::Nothing {
            self.plan = Plan::Another;
        }
    }

    /// As the user let it go before anybody knew what became of it, the same may be there already. What is new is not the same:
    /// it is another event.
    async fn make_anew(&mut self) {
        if !self.is_dropped || self.what == What::New {
            return;
        }
        let change = NewItemChange {
            account: self.world.account,
            call: call(&mut self.world, self.what),
            kept: Some(self.kept()),
        };
        let added = self
            .world
            .store
            .add_item_changes(vec![change.clone()], None);
        if matches!(added.await.unwrap(), ItemsAdded::Step(_)) {
            self.call = change.call;
            self.is_dropped = false;
            if self.handed_out != HandedOut::Nothing {
                self.plan = Plan::Another;
            }
        }
    }

    async fn take(&mut self, step: Step) {
        let store = self.world.store.clone();
        let waiting = self.waiting().await;
        match (step, waiting) {
            (Step::Ask(then), _) => self.ask(then).await,
            (Step::Replace, _) => self.replace(true).await,
            (Step::ReplaceWithoutWords, _) => self.replace(false).await,
            (Step::Retry, Some(one)) => store.retry_item_change(one.id).await.unwrap(),
            (Step::LetGo, Some(one)) => {
                self.is_dropped |= store.let_item_change_go(one.id).await.unwrap();
            }
            (Step::Undo, Some(one)) => {
                if store.undo_item_step(one.step).await.unwrap() {
                    assert_eq!(
                        self.handed_out,
                        HandedOut::Nothing,
                        "nobody can take back an invitation"
                    );
                    self.is_dropped = true;
                }
            }
            (Step::Restart, _) => {
                let account = self.world.account;
                store.item_changes_after_start(account).await.unwrap();
            }
            (Step::Break, _) => break_files(&self.world),
            (Step::Forget, _) => {
                let forget = store.step(|db| db.run("DELETE FROM change_kept", []));
                forget.await.unwrap();
            }
            (Step::Read, _) => self.read().await,
            (Step::Anew, None) => self.make_anew().await,
            (Step::EventGone, _) if self.what != What::New && self.left == Left::All => {
                self.left = Left::NoEvent;
                self.read().await;
            }
            (Step::CalendarGone, _) if self.left != Left::NoCalendar => {
                self.left = Left::NoCalendar;
                let gone = store.calendar_is_gone(self.world.calendars[0], moment(LATE));
                gone.await.unwrap();
            }
            (Step::Anew | Step::EventGone | Step::CalendarGone, _)
            | (Step::Retry | Step::LetGo | Step::Undo, None) => {}
        }
    }

    /// Everything goes well from here on, and the user wants the change: it ends, and is done.
    async fn bring_to_its_end(&mut self) {
        if self.left != Left::All {
            return self.hear_of_its_end().await;
        }
        for _ in 0..12 {
            let Some(one) = self.waiting().await else {
                break;
            };
            if matches!(one.state, ItemState::Question | ItemState::Failed) {
                self.replace(true).await;
            }
            self.ask(Then::Done).await;
            self.read().await;
        }
        assert_eq!(self.waiting().await, None, "it never ends");
        assert!(self.is_dropped || self.is_done);
        let least = u32::from(!self.is_dropped);
        assert!((least..=1).contains(&self.invitations) || self.is_gone_by_others());
    }

    /// What it was about is gone, so it cannot be done: the user hears of that, and it does not go on waiting.
    async fn hear_of_its_end(&mut self) {
        for _ in 0..12 {
            let Some(one) = self.waiting().await else {
                return;
            };
            if matches!(one.state, ItemState::Question | ItemState::Failed) {
                assert!(one.problem.is_some(), "it says why");
                return;
            }
            self.ask(Then::Gone).await;
            if self.left == Left::NoEvent {
                self.read().await;
            }
        }
        panic!("it waits in silence: {:?}", self.waiting().await);
    }

    /// Somebody else had deleted what was to be deleted: nobody was told by us.
    fn is_gone_by_others(&self) -> bool {
        self.what == What::Deleted && self.invitations == 0
    }

    /// All that the next step can depend on.
    async fn standing(&self) -> String {
        let broken = broken_files(self.world.root.path());
        let rows = self.world.store.step(move |db| {
            let files: Vec<(i64, Option<String>, Option<String>)> = db.all(
                "SELECT 0, lower(hex(file)), text FROM change_kept UNION ALL \
                 SELECT 1, lower(hex(kept_file)), kept FROM event_texts ORDER BY 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            let files: Vec<_> = files
                .into_iter()
                .map(|(whose, file, text)| {
                    let is_broken = file.as_ref().is_some_and(|file| broken.contains(file));
                    (whose, file.is_some(), text.is_some(), is_broken)
                })
                .collect();
            let changes: Vec<String> = db.all(
                "SELECT json_array(state, began, stage, tries, problem, due_at, retry_at, event_id IS NULL, \
                    makes_id IS NULL) FROM item_changes",
                [],
                |row| row.get(0),
            )?;
            let events: Vec<String> = db.all(
                "SELECT json_array(calendar_id, remote_id, series, key, title, to_read, is_hidden, waits, told_unknown, \
                    EXISTS (SELECT 1 FROM event_texts WHERE event_id = id)) FROM events ORDER BY 1",
                [],
                |row| row.get(0),
            )?;
            let handed: Vec<String> = db.all(
                "SELECT DISTINCT json_array(h.name LIKE 'key:%', h.kind, max(h.plan - c.plan, -1), CASE h.plan WHEN c.plan THEN h.stage END) \
                 FROM handed_out AS h LEFT JOIN item_changes AS c ON c.id = h.change_id ORDER BY 1",
                [],
                |row| row.get(0),
            )?;
            Ok(format!("{changes:?} {events:?} {files:?} {handed:?}"))
        });
        let kept = rows.await.unwrap();
        let known = (self.is_done, self.is_over, self.invitations);
        let course = (self.handed_out, self.plan, self.left, self.is_dropped);
        format!("{known:?} {course:?} {kept}")
    }
}

fn broken_files(root: &Path) -> BTreeSet<String> {
    let mut broken = BTreeSet::new();
    let Ok(directories) = fs::read_dir(root.join("bodies")) else {
        return broken;
    };
    for directory in directories {
        for file in fs::read_dir(directory.unwrap().path()).unwrap() {
            let file = file.unwrap();
            if fs::read(file.path()).unwrap() == b"broken" {
                broken.insert(file.file_name().into_string().unwrap());
            }
        }
    }
    broken
}

/// What the user wants, and that people hear of it.
fn call(world: &mut World, what: What) -> ItemCall {
    let seen = |occurrence| EventSeen {
        id: id("lunch"),
        occurrence,
    };
    let titled = || EventWish {
        title: Some("dinner".to_owned()),
        ..EventWish::default()
    };
    let work = match what {
        What::New => EventWork::Create {
            key: world.key(),
            draft: Box::new(EventDraft {
                time: time(10),
                says: titled(),
            }),
        },
        What::Changed => EventWork::Change {
            seen: seen(None),
            wish: Box::new(titled()),
            loses: Box::default(),
        },
        What::Answered => EventWork::Answer {
            seen: seen(None),
            reply: Reply::new(Answer::Accepted),
        },
        What::Deleted => EventWork::Delete {
            seen: seen(None),
            note: String::new(),
        },
        What::Cut => EventWork::Cut {
            seen: seen(Some(key(10 + 24))),
            wish: Box::new(titled()),
            key: world.key(),
        },
        What::Moved => {
            return ItemCall::Move(MoveCall {
                from: id("main"),
                event: id("lunch"),
                account: None,
                to: id("other"),
                key: world.key(),
                telling: Telling::People,
                called_off: None,
                at: world.tick(),
            });
        }
    };
    let ItemCall::Event(call) = world.event_call(0, work) else {
        unreachable!("it is about an event")
    };
    ItemCall::Event(EventCall {
        telling: Telling::People,
        ..call
    })
}

/// Goes through everything that can be reached in [`LENGTH`] steps. Two ways that lead to the same standing are followed on once: what
/// comes after it is the same.
async fn go_through(what: What) {
    let mut course = Course::new(what).await;
    let mut seen = BTreeSet::new();
    let mut ways: Vec<(bool, Vec<Step>)> = vec![(false, Vec::new()), (true, Vec::new())];
    for _ in 0..LENGTH {
        let mut next = Vec::new();
        for (is_held, way) in ways {
            for step in STEPS {
                let mut way = way.clone();
                way.push(step);
                course.begin(is_held).await;
                for step in &way {
                    course.take(*step).await;
                }
                assert!(course.invitations <= 1, "{what:?} {is_held} {way:?}");
                if seen.insert(course.standing().await) {
                    course.bring_to_its_end().await;
                    next.push((is_held, way));
                }
            }
        }
        ways = next;
    }
    assert!(seen.len() > 20, "{what:?}: only {}", seen.len());
}

#[tokio::test]
async fn a_new_event_invites_once() {
    go_through(What::New).await;
}

#[tokio::test]
async fn a_change_is_told_once() {
    go_through(What::Changed).await;
}

#[tokio::test]
async fn an_answer_is_given_once() {
    go_through(What::Answered).await;
}

#[tokio::test]
async fn a_deletion_is_told_once() {
    go_through(What::Deleted).await;
}

#[tokio::test]
async fn the_later_part_of_a_series_invites_once() {
    go_through(What::Cut).await;
}

#[tokio::test]
async fn a_move_invites_once() {
    go_through(What::Moved).await;
}
