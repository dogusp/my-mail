//! What was handed out is written down for the meeting and not for the change, and nothing that was wished ends without a word.

use std::collections::BTreeMap;

use my_mail_model::{
    EventNews, EventOutcome, EventRecord, EventSaved, EventWork, ItemChangeId, Kept, MoveCall,
    MoveOutcome, Telling, Told,
};
use proptest::prelude::*;

use super::super::*;
use super::cases::{act, ask, change, delete, end, one_event, only, shown, to_other};
use super::reviewed::{accept, page, put, said};
use super::world::{Kind, World, id, moment};

fn kept(text: &str) -> Kept {
    Kept::new(text.to_owned())
}

fn goes_on(text: &str) -> ItemOutcome {
    ItemOutcome::Move(MoveOutcome::GoesOn(kept(text)))
}

fn saved(news: Vec<EventNews>) -> ItemOutcome {
    ItemOutcome::Event(EventOutcome::Done(EventSaved {
        news,
        told: Told::Nobody,
        is_as_wished: true,
    }))
}

async fn lunch() -> (World, my_mail_model::EventId) {
    let world = World::new(Kind::Apart).await;
    put(&world, page(vec![said("lunch", Some("1"), |_| {})], "1")).await;
    let event = shown(&world, "lunch").await.event;
    (world, event)
}

/// Asks for the only change there is, has the server refuse it, and lets it go.
async fn refused_and_let_go(world: &World) {
    let waiting = only(world).await.id;
    ask(world, waiting).await;
    let refused = world.store.item_change_failed(waiting, "no".to_owned());
    refused.await.unwrap();
    assert!(world.store.let_item_change_go(waiting).await.unwrap());
}

/// The second stage of a move was handed out and failed, and the move got another plan: its second stage can have been done.
#[tokio::test]
async fn a_second_stage_that_was_handed_out_is_never_new_again() {
    let (mut world, name) = one_event(Kind::Files, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    let call = to_other(&mut world, &name);
    world.add(call, Some(event), None).await;
    let waiting = only(&world).await.id;
    assert_eq!(ask(&world, waiting).await.last_at, None);
    end(&world, waiting, goes_on("deleting")).await;
    assert_eq!(ask(&world, waiting).await.last_at, None, "a new stage");
    let failed = world.store.item_change_failed(waiting, "no".to_owned());
    failed.await.unwrap();
    let call = only(&world).await.call;
    let plan = Some(kept("another plan"));
    let replaced = world.store.replace_item_change(waiting, call, plan);
    assert!(replaced.await.unwrap());
    assert!(ask(&world, waiting).await.last_at.is_some());
    end(&world, waiting, goes_on("deleting again")).await;
    assert!(ask(&world, waiting).await.last_at.is_some());
}

/// Letting go of a change does not take back what guests may have got: the same made anew is looked for first.
#[tokio::test]
async fn the_same_made_anew_is_looked_for_until_its_end_is_certain() {
    let (mut world, event) = lunch().await;
    act(&mut world, 0, event, accept("lunch")).await;
    refused_and_let_go(&world).await;
    // Another kind of mail was never handed out.
    act(&mut world, 0, event, change("lunch", "dinner")).await;
    let waiting = only(&world).await.id;
    assert_eq!(ask(&world, waiting).await.last_at, None);
    let news = vec![said("lunch", Some("2"), |_| {})];
    end(&world, waiting, saved(news)).await;
    for is_known in [true, false] {
        act(&mut world, 0, event, accept("lunch")).await;
        let waiting = only(&world).await.id;
        let asked = ask(&world, waiting).await;
        assert_eq!(asked.last_at.is_some(), is_known);
        let news = vec![said("lunch", Some("3"), |_| {})];
        end(&world, waiting, saved(news)).await;
    }
    let left = world
        .store
        .step(|db| db.exists("SELECT 1 FROM handed_out", []));
    assert!(!left.await.unwrap(), "nothing is open");
}

/// The server can have another id for a meeting by then: the name it has in everybody's calendar stays.
#[tokio::test]
async fn a_meeting_is_known_by_the_name_everybody_has_for_it() {
    let mut world = World::new(Kind::Apart).await;
    let named = |name: &str| {
        said(name, Some("1"), |event: &mut EventRecord| {
            "everybody".clone_into(&mut event.uid);
        })
    };
    put(&world, page(vec![named("lunch")], "1")).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, accept("lunch")).await;
    refused_and_let_go(&world).await;
    let news = vec![EventNews::Removed(id("lunch")), named("elsewhere")];
    put(&world, page(news, "2")).await;
    let event = shown(&world, "elsewhere").await.event;
    act(&mut world, 0, event, accept("elsewhere")).await;
    let waiting = only(&world).await.id;
    assert!(ask(&world, waiting).await.last_at.is_some());
}

/// Nothing goes out that nobody could tell later, and nothing takes the record away while its change is there.
#[tokio::test]
async fn the_record_stays_as_long_as_its_change() {
    let (mut world, event) = lunch().await;
    act(&mut world, 0, event, accept("lunch")).await;
    let waiting = only(&world).await.id;
    ask(&world, waiting).await;
    let run = async |sql: &'static str| world.store.step(move |db| db.run(sql, [])).await;
    assert!(run("DELETE FROM handed_out").await.is_err());
    let failed = world.store.item_change_failed(waiting, "no".to_owned());
    failed.await.unwrap();
    assert!(run("DELETE FROM handed_out").await.is_err());
    assert!(run("UPDATE item_changes SET state = 'held'").await.is_err());
    // An account takes everything along.
    let removed = world.store.step(|db| db.run("DELETE FROM accounts", []));
    removed.await.unwrap();
    let left = world
        .store
        .step(|db| db.exists("SELECT 1 FROM handed_out", []));
    assert!(!left.await.unwrap());
}

/// Whoever lets a move or a cut go hears that guests may have the first invitation already: from the first time it was handed out, in any
/// plan of it, and only where people were to hear of it.
#[tokio::test]
async fn a_change_that_waits_says_whether_guests_may_have_heard() {
    for telling in [Telling::People, Telling::Nobody] {
        let (mut world, name) = one_event(Kind::Files, "lunch", 10, None).await;
        let event = shown(&world, "lunch").await.event;
        let ItemCall::Move(call) = to_other(&mut world, &name) else {
            panic!("no move");
        };
        let call = ItemCall::Move(MoveCall { telling, ..call });
        world.add(call, Some(event), None).await;
        let waiting = only(&world).await;
        assert_eq!(waiting.told, ToldGuests::default(), "nothing went out");
        ask(&world, waiting.id).await;
        // Which stage it is in only the provider knows.
        let is_told = telling == Telling::People;
        let told = ToldGuests {
            invited: is_told,
            called_off: is_told,
        };
        assert_eq!(only(&world).await.told, told);
        end(&world, waiting.id, goes_on("deleting")).await;
        assert_eq!(only(&world).await.told, told);
        let failed = world.store.item_change_failed(waiting.id, "no".to_owned());
        failed.await.unwrap();
        let plan = Some(kept("another plan"));
        let replaced = world
            .store
            .replace_item_change(waiting.id, waiting.call, plan);
        assert!(replaced.await.unwrap());
        let one = only(&world).await;
        assert_eq!(one.told, told, "a new plan");
        assert_eq!(one.told_before, ToldGuests::default(), "its own");
        // It is let go, and the same is wished anew.
        let failed = world.store.item_change_failed(one.id, "no".to_owned());
        failed.await.unwrap();
        assert!(world.store.let_item_change_go(one.id).await.unwrap());
        let again = to_other(&mut world, &name);
        let ItemCall::Move(again) = again else {
            panic!("no move");
        };
        let again = ItemCall::Move(MoveCall { telling, ..again });
        world.add(again, Some(event), None).await;
        let one = only(&world).await;
        assert_eq!(one.told, ToldGuests::default(), "nothing went out with it");
        assert_eq!(one.told_before, told, "a second one");
    }
}

/// With nothing to ask with, and nobody to read it from, a change ends at once, whichever came first.
#[tokio::test]
async fn a_change_without_words_ends_with_its_calendar() {
    for is_gone_first in [false, true] {
        for has_plan in [false, true] {
            let (mut world, event) = lunch().await;
            if has_plan {
                let call = to_other(&mut world, "lunch");
                world.add(call, Some(event), None).await;
            } else {
                act(&mut world, 0, event, accept("lunch")).await;
            }
            let waiting = only(&world).await.id;
            ask(&world, waiting).await;
            let store = world.store.clone();
            let failed = store.item_change_failed(waiting, "no".to_owned());
            failed.await.unwrap();
            let lose = store.step(|db| {
                db.run("DELETE FROM change_kept", [])?;
                db.run("UPDATE event_texts SET kept = NULL", [])
            });
            lose.await.unwrap();
            let call = only(&world).await.call;
            if is_gone_first {
                let gone = store.calendar_is_gone(world.calendars[0], moment(5));
                gone.await.unwrap();
            }
            let replaced = store.replace_item_change(waiting, call, None);
            assert!(replaced.await.unwrap());
            if !is_gone_first {
                assert_eq!(only(&world).await.state, ItemState::Ready);
                let gone = store.calendar_is_gone(world.calendars[0], moment(5));
                gone.await.unwrap();
            }
            let one = only(&world).await;
            assert_eq!(one.state, ItemState::Failed);
            assert_eq!(one.problem.as_deref(), Some(CALENDAR_GONE));
            store.retry_item_change(waiting).await.unwrap();
            assert_eq!(only(&world).await.state, ItemState::Failed);
            // It comes back, and with it a way to go on.
            let back = store.step(|db| db.run("UPDATE calendars SET gone_since = NULL", []));
            back.await.unwrap();
            store.retry_item_change(waiting).await.unwrap();
            assert_eq!(only(&world).await.state, ItemState::Ready);
        }
    }
}

/// One thing that was handed out.
#[derive(Debug, Clone, Copy)]
struct Out {
    change: i64,
    meeting: usize,
    kinds: &'static [u8],
}

/// Beside the store: what was handed out, and what nobody has a certain end of.
#[derive(Debug, Default)]
struct Ledger {
    out: Vec<Out>,
    /// The changes of which the last that was heard is that a stage is over.
    next: BTreeMap<i64, bool>,
    /// The changes that got another call after something was handed out.
    another: Vec<i64>,
}

fn kinds(call: &ItemCall) -> &'static [u8] {
    match call {
        ItemCall::Move(_) => &[0, 1],
        ItemCall::Event(call) => match call.work {
            EventWork::Delete { .. } => &[1],
            EventWork::Answer { .. } => &[2],
            _ => &[0],
        },
        ItemCall::Calendar(_) | ItemCall::Contact(_) => &[3],
    }
}

fn meeting(call: &ItemCall) -> usize {
    let name = match call {
        ItemCall::Move(call) => call.event.as_str(),
        ItemCall::Event(call) => call.work.seen().unwrap().id.as_str(),
        ItemCall::Calendar(_) | ItemCall::Contact(_) => "",
    };
    usize::from(name == "b")
}

impl Ledger {
    fn is_new(&self, change: i64, call: &ItemCall) -> bool {
        let own = self.out.iter().any(|out| out.change == change);
        let is_next = self.next.get(&change) == Some(&true) && !self.another.contains(&change);
        let by_others = self.out.iter().any(|out| {
            out.change != change
                && out.meeting == meeting(call)
                && out.kinds.iter().any(|kind| kinds(call).contains(kind))
        });
        (!own || is_next) && !by_others
    }

    fn hand_out(&mut self, change: i64, call: &ItemCall) {
        self.next.insert(change, false);
        for kind in kinds(call) {
            self.out.push(Out {
                change,
                meeting: meeting(call),
                kinds: std::slice::from_ref(kind),
            });
        }
    }

    /// Everything of the same is settled, but for what is still there and was handed out itself.
    fn over(&mut self, change: i64, call: &ItemCall, there: &[i64]) {
        self.out.retain(|out| {
            let is_same = out.meeting == meeting(call) && kinds(call).contains(&out.kinds[0]);
            out.change != change && (!is_same || there.contains(&out.change))
        });
    }
}

struct Life {
    world: World,
    ledger: Ledger,
    held: Vec<i64>,
    is_pending: bool,
    is_gone: bool,
    clock: i64,
}

const NAMES: [&str; 2] = ["a", "b"];

impl Life {
    async fn new() -> Self {
        let world = World::new(Kind::Files).await;
        let news = NAMES.map(|name| said(name, Some("1"), |_| {}));
        put(&world, page(news.to_vec(), "1")).await;
        Self {
            world,
            ledger: Ledger::default(),
            held: Vec::new(),
            is_pending: false,
            is_gone: false,
            clock: 1,
        }
    }

    async fn wish(&mut self, what: usize) {
        let name = NAMES[what % 2];
        let call = match what / 2 {
            0 => self.world.event_call(0, accept(name)),
            1 => self.world.event_call(0, change(name, "t")),
            2 => self.world.event_call(0, delete(name)),
            to => ItemCall::Move(MoveCall {
                from: id("main"),
                event: id(name),
                account: (to == 3).then_some(self.world.far),
                to: id(if to == 3 { "far" } else { "other" }),
                key: self.world.key(),
                telling: Telling::People,
                called_off: None,
                at: self.world.tick(),
            }),
        };
        let new = NewItemChange {
            account: self.world.account,
            call,
            kept: Some(kept("w")),
        };
        let until = what.is_multiple_of(3).then(|| moment(50));
        let added = self.world.store.add_item_changes(vec![new], until).await;
        if let Ok(ItemsAdded::Step(step)) = added {
            self.held.push(step);
        }
    }

    /// Hands out what is first, when there is any.
    async fn ask(&mut self, now: i64) -> Option<ItemChangeId> {
        let store = self.world.store.clone();
        for due in store.items_to_ask(moment(now)).await.unwrap() {
            if due.has_to_be_planned {
                store.plan_item_change(due.id, kept("p")).await.unwrap();
            }
            let asked = store.ask_item_change(due.id, moment(now)).await.unwrap();
            if let Some(asked) = asked {
                let is_new = self.ledger.is_new(due.id.raw(), &asked.call);
                assert_eq!(asked.last_at.is_none(), is_new, "{:?}", self.ledger);
                assert_eq!(due.is_open, !is_new);
                self.ledger.hand_out(due.id.raw(), &asked.call);
                return Some(due.id);
            }
        }
        None
    }

    async fn answer(&mut self, one: &WaitingItem, how: usize) {
        let store = self.world.store.clone();
        let is_move = matches!(one.call, ItemCall::Move(_));
        let outcome = match how % 4 {
            0 if is_move => goes_on("stage"),
            1 if is_move => ItemOutcome::Move(MoveOutcome::ChangedElsewhere(Vec::new())),
            2 if is_move => ItemOutcome::Move(MoveOutcome::Gone),
            0 => saved(vec![said(NAMES[meeting(&one.call)], Some("saved"), |_| {})]),
            1 => ItemOutcome::Event(EventOutcome::ChangedElsewhere(Vec::new())),
            2 => ItemOutcome::Event(EventOutcome::Gone),
            _ => {
                let failed = store.item_change_failed(one.id, "no".to_owned());
                return failed.await.unwrap();
            }
        };
        let now = moment(self.clock);
        let end = store.item_change_done(one.id, outcome, None, now).await;
        match end.unwrap() {
            ItemEnd::GoesOn => {
                self.ledger.next.insert(one.id.raw(), true);
            }
            ItemEnd::Over => {
                let there = store.waiting_items().await.unwrap();
                let there: Vec<_> = there.iter().map(|one| one.id.raw()).collect();
                self.ledger.over(one.id.raw(), &one.call, &there);
                if matches!(&one.call, ItemCall::Event(call) if matches!(call.work, EventWork::Delete { .. }))
                {
                    // It took along what had stopped before it.
                    let meeting = meeting(&one.call);
                    let before = one.id.raw();
                    self.ledger.out.retain(|out| {
                        out.meeting != meeting || out.change > before || there.contains(&out.change)
                    });
                }
            }
            _ => {}
        }
    }

    async fn decide(&mut self, one: &WaitingItem, how: usize) {
        let store = self.world.store.clone();
        match how % 4 {
            0 | 1 => {
                let words = how
                    .is_multiple_of(4)
                    .then(|| kept(&format!("r{}", self.clock)));
                let replaced = store.replace_item_change(one.id, one.call.clone(), words);
                let was_out = self.ledger.next.contains_key(&one.id.raw());
                if replaced.await.unwrap() && was_out {
                    self.ledger.another.push(one.id.raw());
                }
            }
            2 => store.retry_item_change(one.id).await.unwrap(),
            _ => {
                store.let_item_change_go(one.id).await.unwrap();
            }
        }
    }

    async fn on_our_side(&mut self, what: usize) {
        let store = self.world.store.clone();
        match what {
            0 => {
                if let Some(step) = self.held.pop() {
                    store.undo_item_step(step).await.unwrap();
                }
            }
            1 => {
                let forget = store.step(|db| db.run("DELETE FROM change_kept", []));
                forget.await.unwrap();
            }
            2 => {
                let forget = store.step(|db| db.run("UPDATE event_texts SET kept = NULL", []));
                forget.await.unwrap();
            }
            3 => {
                self.world.restart().await;
                self.start().await;
            }
            4 => {
                self.is_pending = !self.is_pending;
                let pending = store.set_removal_pending(self.world.far, self.is_pending);
                pending.await.unwrap();
            }
            _ => self.start().await,
        }
    }

    async fn start(&self) {
        let start = self
            .world
            .store
            .item_changes_after_start(self.world.account);
        start.await.unwrap();
    }

    async fn at_the_server(&mut self, what: usize) {
        let store = self.world.store.clone();
        if what > 5 {
            let calendar = self.world.calendars[what % 2];
            self.is_gone |= what.is_multiple_of(2);
            let gone = store.calendar_is_gone(calendar, moment(self.clock));
            return gone.await.unwrap();
        }
        if self.is_gone {
            return;
        }
        let name = NAMES[what % 2];
        let news = if what > 3 {
            EventNews::Removed(id(name))
        } else {
            said(name, Some(&format!("n{}", self.clock)), |_| {})
        };
        put(&self.world, page(vec![news], "7")).await;
    }

    async fn step(&mut self, (what, how, which): (u8, usize, usize)) {
        self.clock += 1;
        let all = self.world.store.waiting_items().await.unwrap();
        let one = (!all.is_empty()).then(|| all[which % all.len()].clone());
        let is_asked = |one: &WaitingItem| one.state == ItemState::Asked;
        match (what, one) {
            (0..=3, _) => self.wish(how).await,
            (4..=8, _) => {
                self.ask(if what == 4 { 99 } else { 9 }).await;
            }
            (9..=11, _) => {
                if let Some(one) = all.iter().find(|one| is_asked(one)) {
                    self.answer(one, how).await;
                }
            }
            (12, _) => {
                if let Some(one) = all.iter().find(|one| is_asked(one)) {
                    let problem = Some("500".to_owned());
                    let again =
                        self.world
                            .store
                            .item_change_again(one.id, moment(0), problem, how > 3);
                    again.await.unwrap();
                }
            }
            (13..=15, Some(one)) => self.decide(&one, how).await,
            (16 | 17, _) => self.on_our_side(how).await,
            (13.., _) => self.at_the_server(how).await,
        }
        // Whatever stopped says why.
        for one in self.world.store.waiting_items().await.unwrap() {
            let has_stopped = matches!(one.state, ItemState::Failed | ItemState::Question);
            assert!(!has_stopped || one.problem.is_some(), "{one:?}");
        }
    }

    /// Everything is answered, read and counted from here on, and the server has nothing of it any more: each change stops with a
    /// word. What stands behind one that stopped goes on when the user let that one go.
    async fn end(&mut self) {
        let store = self.world.store.clone();
        let back = store.set_removal_pending(self.world.far, false);
        back.await.unwrap();
        self.start().await;
        for _ in 0..80 {
            let all = store.waiting_items().await.unwrap();
            let stopped = all
                .iter()
                .find(|one| matches!(one.state, ItemState::Failed | ItemState::Question));
            if all.is_empty() {
                return;
            }
            if let Some(one) = stopped {
                store.let_item_change_go(one.id).await.unwrap();
            }
            for one in store.events_to_read(50).await.unwrap() {
                let news = vec![said(one.id.as_str(), Some("z"), |_| {})];
                store.put_read_event(one.calendar, news).await.unwrap();
            }
            while let Some(change) = self.ask(999).await {
                let failed = store.item_change_failed(change, "no".to_owned());
                failed.await.unwrap();
            }
            self.world.count().await;
        }
        let waiting = store.waiting_items().await.unwrap();
        panic!("it waits in silence: {waiting:?}");
    }
}

/// So many histories each day; 1,800 went through on 24 December 2026.
const CASES: u32 = 48;

proptest! {
    #![proptest_config(ProptestConfig { cases: CASES, ..ProptestConfig::default() })]

    /// Changes of two meetings in three calendars of two accounts, with a ledger beside them of what was handed out.
    #[test]
    fn what_is_asked_as_new_never_went_out_and_nothing_waits_in_silence(
        steps in prop::collection::vec((0_u8..20, 0_usize..10, 0_usize..6), 1..40),
    ) {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let mut life = Life::new().await;
            for step in steps {
                life.step(step).await;
            }
            life.end().await;
        });
    }
}
