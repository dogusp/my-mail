//! Random histories: what somebody else does at the server, what the user does here, pages that break off, answers and
//! requests that are lost, refusals, and my-mail being ended at any time.
//!
//! After every step, what is shown is what comes out when it is worked out again. In the end, when everything has its outcome,
//! the screen has what the server has. That no call is ever made in another form than the first time, and that no change of ours
//! runs into one of our own, is checked by the server ([`super::world`]).

use my_mail_model::{EventSeen, EventWish, EventWork, MoveCall, Telling, Timestamp};
use proptest::prelude::*;

use super::super::*;
use super::world::{self, DAYS, Fate, Item, Kind, World, id, time};

/// What happens next, and three numbers for which and how.
#[derive(Debug, Clone, Copy)]
enum Step {
    /// Somebody else.
    Elsewhere(u8, u8, u8),
    /// The user.
    User(u8, u8, u8),
    Page(u8, u8),
    Anew(u8),
    Ask(u8, u8),
    Count,
    Undo,
    Read,
    Restart,
    /// The other account is removed.
    Remove,
}

fn step() -> impl Strategy<Value = Step> {
    let any = any::<u8>;
    prop_oneof![
        3 => (any(), any(), any()).prop_map(|(a, b, c)| Step::Elsewhere(a, b, c)),
        14 => (any(), any(), any()).prop_map(|(a, b, c)| Step::User(a, b, c)),
        5 => (any(), any()).prop_map(|(a, b)| Step::Page(a, b)),
        1 => any().prop_map(Step::Anew),
        9 => (any(), any()).prop_map(|(a, b)| Step::Ask(a, b)),
        9 => Just(Step::Count),
        1 => Just(Step::Undo),
        1 => Just(Step::Read),
        1 => Just(Step::Restart),
        1 => prop_oneof![3 => Just(Step::Count), 1 => Just(Step::Remove)],
    ]
}

struct History {
    world: World,
    /// The step that can still be undone.
    held: Option<i64>,
    names: u32,
}

impl History {
    fn pick(&self, which: u8) -> usize {
        usize::from(which) % self.world.calendars.len()
    }

    fn name(&mut self) -> String {
        self.names += 1;
        format!("t{}", self.names)
    }

    fn elsewhere(&mut self, what: u8, which: u8, how: u8) {
        let title = self.name();
        let hour = i64::from(how) % (DAYS / 2 * 24);
        let names: Vec<_> = self.world.server.items.keys().cloned().collect();
        let Some(name) = names.get(usize::from(which) % names.len().max(1)).cloned() else {
            let repeats = how.is_multiple_of(2).then_some((1 + i64::from(how % 3), 5));
            self.world
                .server
                .create(Item::new(self.pick(which), &title, hour, repeats));
            return;
        };
        let planned = {
            let all = self.world.server.items[&name].planned();
            all[usize::from(how) % all.len()]
        };
        match what % 6 {
            0 => {
                let repeats = how.is_multiple_of(2).then_some((1 + i64::from(how % 3), 5));
                self.world
                    .server
                    .create(Item::new(self.pick(which), &title, hour, repeats));
            }
            1 => self.world.server.change(&name, |item| item.title = title),
            2 => self.world.server.change(&name, |item| {
                item.start += 1;
                item.own.clear();
            }),
            3 => self.world.server.delete(&name),
            4 => self.world.server.change(&name, |item| {
                if item.repeats.is_some() {
                    item.own.insert(planned, Some((title, planned + 2)));
                }
            }),
            _ => self.world.server.change(&name, |item| {
                if item.repeats.is_some()
                    && item.own.values().filter(|own| own.is_none()).count() < 3
                {
                    item.own.insert(planned, None);
                }
            }),
        }
    }

    async fn user(&mut self, what: u8, which: u8, how: u8) {
        let title = self.name();
        if what.is_multiple_of(7) {
            let repeats = how.is_multiple_of(2).then_some((1 + i64::from(how % 3), 4));
            let hour = i64::from(how) % (DAYS / 2 * 24);
            self.world
                .create(self.pick(which), &title, hour, repeats)
                .await;
            return;
        }
        let rows = self.world.view().await;
        let Some(row) = rows.get(usize::from(which) % rows.len().max(1)) else {
            return;
        };
        let Some(open) = self
            .world
            .store
            .open_event(row.event, row.key)
            .await
            .unwrap()
        else {
            panic!("what is on the screen can be opened");
        };
        assert_eq!(
            open.event.title.as_str(),
            row.title.as_str(),
            "opened, it says something else: {row:?} {open:?}"
        );
        if let Some(call) = self.call(what % 7, how, &open, row.key, title).await {
            self.add(call, open.id).await;
        }
    }

    /// What the user does with an event that is open. `None` when that cannot be done with it.
    async fn call(
        &mut self,
        what: u8,
        how: u8,
        open: &OpenEvent,
        key: Option<my_mail_model::OccurrenceKey>,
        title: String,
    ) -> Option<ItemCall> {
        let calendar = self
            .world
            .calendars
            .iter()
            .position(|one| *one == open.calendar)
            .unwrap();
        let occurrence = key.filter(|_| what != 1 && what != 2);
        let series = match &open.event.kind {
            my_mail_model::EventKind::Occurrence { series, .. } => series.clone(),
            _ => open.event.id.clone(),
        };
        let seen = EventSeen {
            id: match occurrence {
                Some(_) => open.event.id.clone(),
                None => series.clone(),
            },
            occurrence,
        };
        let titled = Box::new(EventWish {
            title: Some(title),
            ..EventWish::default()
        });
        let work = match what {
            // Of all of it, or of one.
            1 | 3 => EventWork::Change {
                seen,
                wish: titled,
                loses: Box::default(),
            },
            2 => {
                let first = self.first(open, &series).await?;
                EventWork::Change {
                    seen,
                    wish: Box::new(EventWish {
                        time: Some(time(first + 1 + i64::from(how % 5))),
                        ..EventWish::default()
                    }),
                    loses: Box::default(),
                }
            }
            4 => EventWork::Delete {
                seen,
                note: String::new(),
            },
            5 => {
                let key = key?;
                let seen = EventSeen {
                    id: series,
                    occurrence: Some(key),
                };
                if self.is_first(open, key).await {
                    return None;
                }
                if how.is_multiple_of(2) {
                    EventWork::End { seen }
                } else {
                    EventWork::Cut {
                        seen,
                        wish: titled,
                        key: self.world.key(),
                    }
                }
            }
            _ => {
                let there = self.world.calendars.len();
                let to = (calendar + 1 + usize::from(how) % (there - 1)) % there;
                let accounts = [self.world.account, self.world.account, self.world.far];
                return Some(ItemCall::Move(MoveCall {
                    from: id(&self.world.server.calendars[calendar]),
                    event: series,
                    account: (accounts[to] != accounts[calendar]).then_some(accounts[to]),
                    to: id(&self.world.server.calendars[to]),
                    key: self.world.key(),
                    telling: Telling::Nobody,
                    called_off: None,
                    at: self.world.tick(),
                }));
            }
        };
        Some(self.world.event_call(calendar, work))
    }

    async fn add(&mut self, call: ItemCall, event: my_mail_model::EventId) {
        let is_held = self.names.is_multiple_of(4);
        // Long enough that only the end of the history comes after it.
        let due = is_held.then(|| Timestamp::from_unix_millis(1_000_000));
        let added = self.world.add(call, Some(event), due).await;
        if let (true, ItemsAdded::Step(step)) = (is_held, added) {
            self.held = Some(step);
        }
    }

    /// The hour a series begins by now.
    async fn first(&self, open: &OpenEvent, series: &my_mail_model::RemoteId) -> Option<i64> {
        let calendar = open.calendar.raw();
        let series = series.as_str().to_owned();
        let time = self
            .world
            .store
            .call(move |connection, path| {
                let db = crate::db::Db::new(connection, path);
                let Some(row) = rows::EventRow::root(db, calendar, &series)? else {
                    return Ok(None);
                };
                let calendar = rows::calendar(db, calendar)?.unwrap();
                Ok(shown::root(db, &calendar, &row, i64::MAX)?.map(|root| root.event.moments))
            })
            .await
            .unwrap();
        time.flatten().map(|(from, _)| world::hour_of(from))
    }

    /// Whether nothing of the series is before this one: then it is no cut.
    async fn is_first(&self, open: &OpenEvent, key: my_mail_model::OccurrenceKey) -> bool {
        let calendar = open.calendar.raw();
        let series = match &open.event.kind {
            my_mail_model::EventKind::Occurrence { series, .. } => series.as_str().to_owned(),
            _ => open.event.id.as_str().to_owned(),
        };
        let first: Option<String> = self
            .world
            .store
            .call(move |connection, path| {
                crate::db::Db::new(connection, path).first(
                    "SELECT min(o.key) FROM events AS e JOIN occurrences AS o ON o.event_id = e.id \
                     WHERE e.calendar_id = ?1 AND coalesce(e.series, e.remote_id) = ?2",
                    rusqlite::params![calendar, series],
                    |row| row.get(0),
                )
            })
            .await
            .unwrap();
        first.is_none_or(|first| first >= key.to_string())
    }

    async fn step(&mut self, step: Step) {
        match step {
            Step::Elsewhere(what, which, how) => self.elsewhere(what, which, how),
            Step::User(what, which, how) => self.user(what, which, how).await,
            Step::Page(calendar, size) => {
                self.world
                    .page(
                        self.pick(calendar),
                        usize::from(size / 128),
                        usize::from(1 + size % 5),
                    )
                    .await;
            }
            Step::Anew(calendar) => {
                let which = usize::from(calendar / 128);
                self.world.anew(self.pick(calendar), which).await;
            }
            Step::Ask(which, fate) => {
                let fate = match fate % 8 {
                    0 => Fate::LostRequest,
                    1 | 2 => Fate::LostAnswer,
                    3 => Fate::Refused,
                    _ => Fate::Fine,
                };
                self.world.ask(usize::from(which), fate).await;
            }
            Step::Count => self.world.count().await,
            Step::Undo => {
                if let Some(step) = self.held.take() {
                    self.world.store.undo_item_step(step).await.unwrap();
                }
            }
            Step::Read => self.world.read_whole().await,
            Step::Restart => self.world.restart().await,
            Step::Remove => {
                if self.world.calendars.len() == 3 {
                    self.world.remove_far().await;
                }
            }
        }
        self.world.check().await;
    }

    /// Everything comes to its end: what failed or asks something is let go.
    async fn settle(&mut self) {
        self.world.now = 1_000_001;
        for _ in 0..400 {
            self.world.count().await;
            if self.world.ask(0, Fate::Fine).await {
                continue;
            }
            let waiting = self.world.store.waiting_items().await.unwrap();
            let Some(one) = waiting.first() else { break };
            let stopped = waiting
                .iter()
                .find(|one| matches!(one.state, ItemState::Question | ItemState::Failed))
                .unwrap_or_else(|| panic!("{one:?} waits for nothing"));
            assert!(
                self.world
                    .store
                    .let_item_change_go(stopped.id)
                    .await
                    .unwrap()
            );
        }
        assert_eq!(self.world.store.waiting_items().await.unwrap(), []);
        self.world.sync().await;
        self.world.read_whole().await;
        self.world.count().await;
        self.world.check().await;
    }
}

async fn run(kind: Kind, is_alone: bool, steps: &[Step]) {
    let mut history = History {
        world: World::with_windows(kind, true).await,
        held: None,
        names: 0,
    };
    for (number, step) in steps.iter().enumerate() {
        // Nobody else gets in the way for a while, so that many changes of ours stand behind each other.
        if !(is_alone && number > 5 && matches!(step, Step::Elsewhere(..))) {
            history.step(*step).await;
        }
    }
    history.settle().await;
    let world = &history.world;
    assert_eq!(world.screen().await, world.server_screen());
    let left: u32 = world
        .store
        .call(|connection, path| {
            crate::db::Db::new(connection, path).count(
                "SELECT count(*) FROM events WHERE NOT EXISTS (SELECT 1 FROM event_texts AS t WHERE t.event_id = id)",
                [],
            )
        })
        .await
        .unwrap();
    assert_eq!(left, 0, "rows nobody speaks for");
}

/// A series is moved, and then all of it is changed by way of an occurrence that spoke for itself before: what was kept of that is older
/// than our own move, and is no word about the series.
#[tokio::test]
async fn a_series_is_changed_from_an_occurrence_of_before_its_move() {
    use Step::{Ask, Count, Elsewhere, Page, Undo, User};
    let steps = [
        User(49, 0, 82),
        Elsewhere(0, 0, 0),
        Elsewhere(0, 0, 0),
        Page(14, 119),
        Undo,
        Ask(213, 14),
        User(112, 230, 67),
        Count,
        User(255, 141, 39),
        Ask(83, 188),
        Ask(162, 75),
        User(37, 53, 94),
        Ask(212, 61),
        User(79, 131, 233),
    ];
    run(Kind::There, false, &steps).await;
}

/// Later changes of a series that was moved behind one of whose answer nobody knows, and somebody else's words among them.
#[tokio::test]
async fn words_of_others_among_many_changes_of_a_series_stay() {
    use Step::{Ask, Count, Elsewhere, Page, Remove, User};
    let steps = [
        User(8, 0, 0),
        Elsewhere(0, 0, 0),
        Elsewhere(1, 0, 0),
        Elsewhere(25, 0, 0),
        User(1, 48, 126),
        User(180, 88, 53),
        User(27, 205, 91),
        User(40, 234, 49),
        User(119, 17, 61),
        User(55, 149, 192),
        Elsewhere(204, 91, 154),
        User(246, 241, 13),
        User(59, 152, 81),
        User(123, 38, 241),
        User(63, 96, 244),
        User(183, 146, 104),
        User(154, 206, 178),
        Elsewhere(165, 252, 105),
        Page(46, 27),
        Ask(77, 135),
        Remove,
        Ask(84, 210),
        User(212, 113, 82),
        User(117, 112, 211),
        User(66, 14, 226),
        Count,
        User(91, 170, 14),
        Ask(143, 61),
        Elsewhere(212, 41, 160),
        Count,
        User(42, 156, 103),
        Ask(29, 196),
        User(54, 185, 4),
        User(232, 124, 178),
    ];
    run(Kind::There, false, &steps).await;
}

/// So many histories.
const CASES: u32 = 48;

proptest! {
    #![proptest_config(ProptestConfig {
        cases: CASES,
        failure_persistence: None,
        max_shrink_iters: 250,
        ..ProptestConfig::default()
    })]

    #[test]
    fn the_screen_comes_to_what_the_server_has(
        kind in prop_oneof![Just(Kind::There), Just(Kind::Apart), Just(Kind::Files)],
        is_alone in any::<bool>(),
        steps in proptest::collection::vec(step(), 1..90),
    ) {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(run(kind, is_alone, &steps));
    }
}
