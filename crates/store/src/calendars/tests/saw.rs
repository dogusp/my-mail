//! Several changes of the same wait, and somebody else writes something before, between and after them: what they wrote is never gone without
//! a question. That it is not is looked at by [`World::ask`], whenever a call reaches the server.

use my_mail_model::{
    EventKind, EventNews, EventOutcome, EventSaved, EventSeen, EventWish, EventWork, Kept,
    OccurrenceKey, RemoteId, StoredEvent, Told,
};
use proptest::prelude::*;

use super::super::*;
use super::cases::{act, ask, change, end, one_event, shown};
use super::world::{Fate, Item, Kind, World, key, time};

const KINDS: [Kind; 3] = [Kind::There, Kind::Apart, Kind::Files];

/// What a change is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum About {
    Single,
    /// The second of five.
    Occurrence,
    Series,
}

const ABOUT: [About; 3] = [About::Single, About::Occurrence, About::Series];
/// The hour the second one is planned for.
const SECOND: i64 = 34;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Work {
    Title,
    Time,
    Delete,
}

/// What somebody else writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Theirs {
    Title,
    Notes,
    OccurrenceTitle,
    CalledOff,
}

struct Scene {
    world: World,
    name: String,
    about: About,
    /// As the user sees it.
    event: my_mail_model::EventId,
    seen: EventSeen,
    written: u32,
    /// A change was done, and its answer was lost.
    is_unheard: bool,
}

impl Scene {
    async fn new(kind: Kind, about: About) -> Self {
        let repeats = (about != About::Single).then_some((1, 5));
        let (mut world, name) = one_event(kind, "lunch", 10, repeats).await;
        // With the words about it, which a list may not have.
        let news = world.server.news(&name, true);
        let calendar = world.calendars[0];
        world.store.put_read_event(calendar, news).await.unwrap();
        world.count().await;
        let rows = world.view().await;
        let wanted: Option<OccurrenceKey> = (about == About::Occurrence).then(|| key(SECOND));
        let row = rows
            .into_iter()
            .find(|row| wanted.is_none() || row.key == wanted)
            .unwrap();
        let open = world.store.open_event(row.event, row.key).await;
        let open = open.unwrap().unwrap();
        let series: RemoteId = match &open.event.kind {
            EventKind::Occurrence { series, .. } => series.clone(),
            _ => open.event.id.clone(),
        };
        let seen = EventSeen {
            id: if wanted.is_some() {
                open.event.id
            } else {
                series
            },
            occurrence: wanted,
        };
        Self {
            world,
            name,
            about,
            event: open.id,
            seen,
            written: 0,
            is_unheard: false,
        }
    }

    async fn change(&mut self, work: Work) {
        self.written += 1;
        let first = if self.about == About::Occurrence {
            SECOND
        } else {
            10
        };
        let wish = |wish: EventWish| EventWork::Change {
            seen: self.seen.clone(),
            wish: Box::new(wish),
            loses: Box::default(),
        };
        let work = match work {
            Work::Title => wish(EventWish {
                title: Some(format!("ours {}", self.written)),
                ..EventWish::default()
            }),
            Work::Time => wish(EventWish {
                time: Some(time(first + i64::from(self.written))),
                ..EventWish::default()
            }),
            Work::Delete => EventWork::Delete {
                seen: self.seen.clone(),
                note: String::new(),
            },
        };
        act(&mut self.world, 0, self.event, work).await;
    }

    fn elsewhere(&mut self, theirs: Theirs) {
        if !self.world.server.items.contains_key(&self.name) {
            return;
        }
        self.world.server.change(&self.name, |item| {
            let is_series = item.repeats.is_some();
            let of = item.planned().get(1).copied();
            match (theirs, of.filter(|_| is_series)) {
                (Theirs::Title, _) => "theirs".clone_into(&mut item.title),
                (Theirs::OccurrenceTitle, Some(of)) => {
                    item.own.insert(of, Some(("theirs".to_owned(), of)));
                }
                (Theirs::CalledOff, Some(of)) => {
                    item.own.insert(of, None);
                }
                _ => "their notes".clone_into(&mut item.about),
            }
        });
    }

    async fn states(&self) -> Vec<(ItemState, Option<String>)> {
        let waiting = self.world.store.waiting_items().await.unwrap();
        waiting
            .into_iter()
            .map(|one| (one.state, one.problem))
            .collect()
    }
}

/// The server did the first change and its answer was lost, somebody else wrote something, and then the answer comes with theirs in it.
#[tokio::test]
async fn what_an_answer_brings_of_others_is_asked_about() {
    for kind in KINDS {
        for about in ABOUT {
            for second in [Work::Title, Work::Delete] {
                for theirs in [Theirs::Title, Theirs::Notes] {
                    if (about, theirs) == (About::Occurrence, Theirs::Notes) {
                        // The notes are the series', and stay whatever becomes of one of it.
                        continue;
                    }
                    let what = format!("{kind:?} {about:?} {second:?} {theirs:?}");
                    let mut scene = Scene::new(kind, about).await;
                    scene.change(Work::Time).await;
                    scene.change(second).await;
                    assert!(scene.world.ask(0, Fate::LostAnswer).await, "{what}");
                    // An occurrence with words of its own does not say what its series says now.
                    let theirs = match (about, theirs) {
                        (About::Occurrence, Theirs::Title) => Theirs::OccurrenceTitle,
                        (_, theirs) => theirs,
                    };
                    scene.elsewhere(theirs);
                    // The one that was lost comes to its end, and the later one must not be sent.
                    while scene.world.ask(0, Fate::Fine).await {}
                    let states = scene.states().await;
                    let asks = (
                        ItemState::Question,
                        Some(super::super::CHANGED_ELSEWHERE.to_owned()),
                    );
                    assert_eq!(states, [asks], "{what}");
                    let item = &scene.world.server.items[&scene.name];
                    let own = item.own.values().flatten().any(|own| own.0 == "theirs");
                    let is_theirs = own || item.title == "theirs" || item.about == "their notes";
                    assert!(is_theirs, "{what}");
                }
            }
        }
    }
}

/// The server made an event and nobody heard of it. Somebody else gave it another title before the user's own later one could go out.
#[tokio::test]
async fn a_later_title_asks_when_the_new_event_got_another_one_elsewhere() {
    for kind in KINDS {
        for is_renamed in [false, true] {
            let what = format!("{kind:?} {is_renamed}");
            let mut world = World::new(kind).await;
            let made = world.create(0, "lunch", 10, None).await;
            assert!(matches!(made, ItemsAdded::Step(_)), "{what}");
            world.count().await;
            let event = shown(&world, "lunch").await.event;
            let open = world.store.open_event(event, None).await.unwrap();
            let name = open.unwrap().event.id;
            act(&mut world, 0, event, change(name.as_str(), "ours")).await;
            assert!(world.ask(0, Fate::LostAnswer).await, "{what}");
            let on_server: Vec<String> = world.server.items.keys().cloned().collect();
            let [made] = on_server.as_slice() else {
                panic!("{what}: {on_server:?}")
            };
            if is_renamed {
                let rename = |item: &mut Item| "theirs".clone_into(&mut item.title);
                world.server.change(made, rename);
            }
            while world.ask(0, Fate::Fine).await {}
            let waiting = world.store.waiting_items().await.unwrap();
            let states: Vec<_> = waiting
                .iter()
                .map(|one| (one.state, one.problem.as_deref()))
                .collect();
            let asks = (ItemState::Question, Some(super::super::CHANGED_ELSEWHERE));
            let (expected, title) = if is_renamed {
                (vec![asks], "theirs")
            } else {
                (Vec::new(), "ours")
            };
            assert_eq!(states, expected, "{what}");
            assert_eq!(world.server.items[made].title, title, "{what}");
        }
    }
}

/// Two changes and a deletion of a series: the first one's answer was lost, and somebody else wrote its title before it came to its end.
#[tokio::test]
async fn a_deletion_behind_a_question_takes_nothing_of_others_away() {
    for kind in KINDS {
        for about in ABOUT {
            let mut scene = Scene::new(kind, about).await;
            for work in [Work::Time, Work::Title, Work::Delete] {
                scene.change(work).await;
            }
            assert!(scene.world.ask(0, Fate::LostAnswer).await);
            scene.elsewhere(if about == About::Occurrence {
                Theirs::OccurrenceTitle
            } else {
                Theirs::Title
            });
            // Whoever asks looks whether something of others is gone.
            while scene.world.ask(0, Fate::Fine).await {}
            let item = scene.world.server.items.get(&scene.name);
            let is_there = item.is_some_and(|item| {
                item.title == "theirs" || item.own.values().flatten().any(|own| own.0 == "theirs")
            });
            assert!(is_there, "{kind:?} {about:?}");
        }
    }
}

/// Whoever was asked about what their changes hid, and wants theirs all the same, is not asked again about that.
#[tokio::test]
async fn what_the_user_agreed_to_is_not_asked_again() {
    for kind in KINDS {
        for about in ABOUT {
            for last in [Work::Title, Work::Delete] {
                for is_first_first in [true, false] {
                    let what = format!("{kind:?} {about:?} {last:?} {is_first_first}");
                    let mut scene = Scene::new(kind, about).await;
                    scene.change(Work::Title).await;
                    scene.elsewhere(if about == About::Occurrence {
                        Theirs::OccurrenceTitle
                    } else {
                        Theirs::Title
                    });
                    scene.world.sync().await;
                    scene.change(Work::Time).await;
                    scene.change(last).await;
                    let mut times = 0;
                    loop {
                        while scene.world.ask(0, Fate::Fine).await {}
                        let mut waiting = scene.world.store.waiting_items().await.unwrap();
                        if waiting.is_empty() {
                            break;
                        }
                        times += 1;
                        assert!(times < 5, "{what}: {waiting:#?}");
                        waiting.retain(|one| one.state == ItemState::Question);
                        if !is_first_first {
                            waiting.reverse();
                        }
                        let one = waiting.swap_remove(0);
                        scene.world.keep_mine(&one).await;
                    }
                    let item = scene.world.server.items.get(&scene.name);
                    let is_there = item.is_some_and(|item| {
                        let own = item.own.values().flatten();
                        item.title == "theirs" || own.into_iter().any(|own| own.0 == "theirs")
                    });
                    assert!(!is_there, "{what}");
                }
            }
        }
    }
}

/// Where nobody else wrote anything, nobody is asked, whichever answer was lost.
#[tokio::test]
async fn nobody_is_asked_about_their_own_changes() {
    let works = [Work::Title, Work::Time, Work::Title, Work::Time];
    for kind in KINDS {
        for about in ABOUT {
            for last in [Work::Title, Work::Delete] {
                for fate in [Fate::Fine, Fate::LostAnswer, Fate::LostRequest] {
                    let mut scene = Scene::new(kind, about).await;
                    for work in works.into_iter().chain([last]) {
                        scene.change(work).await;
                    }
                    while scene.world.ask(0, fate).await {
                        if fate != Fate::Fine {
                            scene.world.ask(0, Fate::Fine).await;
                        }
                        scene.world.count().await;
                    }
                    let what = format!("{kind:?} {about:?} {last:?} {fate:?}");
                    assert_eq!(scene.states().await, [], "{what}");
                }
            }
        }
    }
}

/// Some servers list the occurrences that say what their series says too. Whoever changes one of those names the series, and goes with its text:
/// that is what the user saw, and nobody is asked about it with the next change.
#[tokio::test]
async fn a_plain_occurrence_is_changed_as_its_series_has_it() {
    let mut scene = Scene::new(Kind::There, About::Occurrence).await;
    let calendar = scene.world.calendars[0];
    let open = scene.world.store.open_event(scene.event, None).await;
    let open = open.unwrap().unwrap();
    let series = open.series.unwrap();
    let whole = scene.world.store.open_event(series, None).await;
    let whole = whole.unwrap().unwrap().event;
    let kept = |text: &str| Some(Kept::new(text.to_owned()));
    let news = |event: &my_mail_model::EventRecord, text: &str| {
        EventNews::Event(Box::new(StoredEvent {
            event: event.clone(),
            kept: kept(text),
            kept_with: None,
        }))
    };
    let both = vec![news(&whole, "the series"), news(&open.event, "only this")];
    let put = scene.world.store.put_read_event(calendar, both).await;
    put.unwrap();

    let titled = |occurrence, title: &str| EventWork::Change {
        seen: EventSeen {
            id: whole.id.clone(),
            occurrence,
        },
        wish: Box::new(EventWish {
            title: Some(title.to_owned()),
            ..EventWish::default()
        }),
        loses: Box::default(),
    };
    let one = titled(Some(key(SECOND)), "this one");
    act(&mut scene.world, 0, series, one).await;
    act(&mut scene.world, 0, series, titled(None, "all")).await;
    let waiting = scene.world.store.waiting_items().await.unwrap();
    let [first, second] = &waiting[..] else {
        panic!("{waiting:?}")
    };
    assert_eq!(ask(&scene.world, first.id).await.kept, kept("the series"));

    let mut now = open.event.clone();
    now.title = my_mail_model::Subject::new("this one");
    now.kind = EventKind::Occurrence {
        series: whole.id.clone(),
        key: key(SECOND),
        differs: true,
    };
    let saved = EventSaved {
        news: vec![news(&now, "only this, changed")],
        told: Told::Nobody,
        is_as_wished: true,
    };
    let done = ItemOutcome::Event(EventOutcome::Done(saved));
    assert_eq!(end(&scene.world, first.id, done).await, ItemEnd::Over);
    // It goes out, and nobody is asked.
    assert_eq!(ask(&scene.world, second.id).await.kept, kept("the series"));
}

fn kind() -> impl Strategy<Value = Kind> {
    prop_oneof![Just(Kind::There), Just(Kind::Apart), Just(Kind::Files)]
}

fn about() -> impl Strategy<Value = About> {
    prop_oneof![
        Just(About::Single),
        Just(About::Occurrence),
        Just(About::Series)
    ]
}

fn works() -> impl Strategy<Value = Vec<Work>> {
    let work = prop_oneof![Just(Work::Title), Just(Work::Time), Just(Work::Delete)];
    proptest::collection::vec(work, 2..4)
}

/// What happens before a step: something of somebody else, and whether it is read.
fn gap() -> impl Strategy<Value = (Option<Theirs>, bool, bool)> {
    let theirs = prop_oneof![
        Just(Theirs::Title),
        Just(Theirs::Notes),
        Just(Theirs::OccurrenceTitle),
        Just(Theirs::CalledOff)
    ];
    (
        proptest::option::weighted(0.4, theirs),
        any::<bool>(),
        any::<bool>(),
    )
}

fn fate() -> impl Strategy<Value = Fate> {
    prop_oneof![
        3 => Just(Fate::Fine),
        3 => Just(Fate::LostAnswer),
        1 => Just(Fate::LostRequest),
        1 => Just(Fate::Refused)
    ]
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 160,
        failure_persistence: None,
        max_shrink_iters: 200,
        ..ProptestConfig::default()
    })]

    /// Two or three changes, and somebody else between any two steps.
    #[test]
    fn what_somebody_else_wrote_is_never_gone_without_a_question(
        kind in kind(),
        about in about(),
        works in works(),
        steps in proptest::collection::vec((gap(), fate()), 1..9),
    ) {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let mut scene = Scene::new(kind, about).await;
            for work in works {
                scene.change(work).await;
            }
            for ((theirs, is_read, is_counted), fate) in steps {
                if let Some(theirs) = theirs {
                    scene.elsewhere(theirs);
                }
                if is_read {
                    scene.world.sync().await;
                }
                if is_counted {
                    scene.world.count().await;
                }
                scene.world.ask(0, fate).await;
                scene.world.check().await;
            }
        });
    }
}

/// The user's second change is made after somebody else's words were read, which their first one hides from them.
#[tokio::test]
async fn what_an_own_change_hides_is_asked_about() {
    let mut wrong = Vec::new();
    for kind in KINDS {
        for about in ABOUT {
            for first in [None, Some(Fate::LostAnswer), Some(Fate::LostRequest)] {
                for second in [Work::Title, Work::Delete] {
                    let what = format!("{kind:?} {about:?} {first:?} {second:?}");
                    let mut scene = Scene::new(kind, about).await;
                    scene.change(Work::Title).await;
                    if let Some(fate) = first {
                        assert!(scene.world.ask(0, fate).await);
                    }
                    let theirs = if about == About::Occurrence {
                        Theirs::OccurrenceTitle
                    } else {
                        Theirs::Title
                    };
                    scene.elsewhere(theirs);
                    scene.world.sync().await;
                    scene.world.count().await;
                    let rows = scene.world.view().await;
                    let is_seen = rows.iter().any(|row| row.title.as_str() == "theirs");
                    scene.change(second).await;
                    for _ in 0..12 {
                        if !scene.world.ask(0, Fate::Fine).await {
                            break;
                        }
                    }
                    let states = scene.states().await;
                    let there = scene
                        .world
                        .server
                        .items
                        .get(&scene.name)
                        .is_some_and(|item| {
                            item.title == "theirs"
                                || item.own.values().flatten().any(|own| own.0 == "theirs")
                        });
                    if !is_seen && !there {
                        wrong.push(format!("{what} {states:?}"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

const HIDDEN: (ItemState, &str) = (ItemState::Question, "changed_elsewhere");

impl Scene {
    /// Theirs lies under the first of the user's, so nobody sees it.
    async fn with_theirs_hidden(kind: Kind, about: About, later: Option<Work>) -> Self {
        let mut scene = Self::new(kind, about).await;
        scene.change(Work::Title).await;
        scene.elsewhere(if about == About::Occurrence {
            Theirs::OccurrenceTitle
        } else {
            Theirs::Title
        });
        scene.world.sync().await;
        scene.world.count().await;
        let rows = scene.world.view().await;
        assert!(rows.iter().all(|row| row.title.as_str() != "theirs"));
        if let Some(later) = later {
            scene.change(later).await;
        }
        scene
    }

    async fn first(&self) -> crate::WaitingItem {
        let waiting = self.world.store.waiting_items().await.unwrap();
        waiting.into_iter().next().unwrap()
    }

    async fn ask_all(&mut self) {
        while self.world.ask(0, Fate::Fine).await {}
    }

    fn has_theirs(&self) -> bool {
        let item = self.world.server.items.get(&self.name);
        item.is_some_and(|item| {
            let of_its_own = item.own.values().flatten().any(|own| own.0 == "theirs");
            item.title == "theirs" || of_its_own
        })
    }

    /// The last of the user's changes asks, and theirs is there.
    async fn asks_about_theirs(&self, what: &str) {
        let states = self.states().await;
        let last = states
            .last()
            .map(|(state, problem)| (*state, problem.as_deref().unwrap_or_default()));
        assert_eq!(last, Some(HIDDEN), "{what}");
        assert!(self.has_theirs(), "{what}");
    }
}

/// What an own change hid stays hidden however that change ends: refused and let go, asked about and let go, or taken back.
#[tokio::test]
async fn what_was_hidden_stays_so_when_the_change_that_hid_it_goes() {
    for kind in KINDS {
        for about in ABOUT {
            for later in [Work::Title, Work::Time, Work::Delete] {
                for asked in [false, true] {
                    let what = format!("{kind:?} {about:?} {later:?} asked {asked}");
                    let mut scene = Scene::with_theirs_hidden(kind, about, Some(later)).await;
                    let first = scene.first().await.id;
                    if asked {
                        scene.ask_all().await;
                        assert_eq!(scene.states().await[0].0, ItemState::Question, "{what}");
                    } else {
                        let failed = scene.world.store.item_change_failed(first, "no".to_owned());
                        failed.await.unwrap();
                    }
                    let gone = scene.world.store.let_item_change_go(first).await;
                    assert!(gone.unwrap(), "{what}");
                    scene.ask_all().await;
                    scene.asks_about_theirs(&what).await;
                    // Yes is yes: it is not asked a second time.
                    let one = scene.first().await;
                    scene.world.keep_mine(&one).await;
                    scene.ask_all().await;
                    assert_eq!(scene.states().await, [], "{what}");
                }
            }
        }
    }
}

/// Another call in its place was no word about what somebody else wrote, nor was the answer to another question.
#[tokio::test]
async fn only_the_answer_about_others_agrees_to_what_they_wrote() {
    for kind in KINDS {
        for about in ABOUT {
            for later in [None, Some(Work::Delete)] {
                for is_question in [false, true] {
                    let what = format!("{kind:?} {about:?} {later:?} question {is_question}");
                    let mut scene = Scene::with_theirs_hidden(kind, about, later).await;
                    let first = scene.first().await;
                    let store = &scene.world.store;
                    let who = "invitations_undecided".to_owned();
                    if is_question {
                        store.item_change_question(first.id, who).await.unwrap();
                    } else {
                        store.item_change_failed(first.id, who).await.unwrap();
                    }
                    // What is known now has theirs in it, and nobody showed it to them.
                    let now = store.item_kept(first.id).await.unwrap();
                    let decided = store.replace_item_change(first.id, first.call, now).await;
                    assert!(decided.unwrap(), "{what}");
                    scene.ask_all().await;
                    assert!(scene.has_theirs(), "{what}");
                    let (state, problem) = scene.states().await.remove(0);
                    assert_eq!((state, problem.as_deref().unwrap()), HIDDEN, "{what}");
                }
            }
        }
    }
}

/// The same for one that takes another's place, when the text of the first is that of what is known now.
#[tokio::test]
async fn one_in_place_of_another_asks_about_what_that_one_hid() {
    for kind in KINDS {
        for about in ABOUT {
            let mut scene = Scene::with_theirs_hidden(kind, about, None).await;
            let first = scene.first().await;
            let store = &scene.world.store;
            let whole = store.item_change_question(first.id, "whole_series".to_owned());
            whole.await.unwrap();
            let change = crate::NewItemChange {
                account: first.account,
                call: first.call,
                kept: store.item_kept(first.id).await.unwrap(),
            };
            let exchanged = store.exchange_item_change(first.id, change, Vec::new());
            let exchanged = exchanged.await.unwrap();
            assert!(matches!(
                exchanged,
                crate::Exchanged::Added(crate::ItemsAdded::Step(_))
            ));
            scene.ask_all().await;
            scene
                .asks_about_theirs(&format!("{kind:?} {about:?}"))
                .await;
        }
    }
}

/// Anything that can happen to changes that wait.
#[derive(Debug, Clone, Copy)]
enum Turn {
    Mine(Work),
    /// The title, which the user's own can hide.
    Theirs,
    Beside(Theirs),
    Read,
    Count,
    Ask(usize, Fate),
    /// "Yes" to whatever the first one asks.
    Yes,
    /// One of them stops: refused, or with a question about something else.
    Stop(usize, bool),
    /// Another call takes the place of one that stopped.
    Replace(usize),
    LetGo(usize),
    /// The last step is taken back.
    Undo,
}

fn turn() -> impl Strategy<Value = Turn> {
    let work = prop_oneof![Just(Work::Title), Just(Work::Time), Just(Work::Delete)];
    let beside = prop_oneof![Just(Theirs::Notes), Just(Theirs::CalledOff)];
    prop_oneof![
        4 => work.prop_map(Turn::Mine),
        2 => Just(Turn::Theirs),
        1 => beside.prop_map(Turn::Beside),
        3 => Just(Turn::Read),
        1 => Just(Turn::Count),
        4 => (0_usize..3, fate()).prop_map(|(which, fate)| Turn::Ask(which, fate)),
        1 => Just(Turn::Yes),
        2 => (0_usize..3, any::<bool>()).prop_map(|(which, asks)| Turn::Stop(which, asks)),
        2 => (0_usize..3).prop_map(Turn::Replace),
        2 => (0_usize..3).prop_map(Turn::LetGo),
        1 => Just(Turn::Undo),
    ]
}

impl Scene {
    /// Whether the user can still change it.
    async fn is_open(&self) -> bool {
        let store = &self.world.store;
        let waiting = store.waiting_items().await.unwrap();
        let is_deleted = |one: &crate::WaitingItem| {
            let ItemCall::Event(call) = &one.call else {
                return false;
            };
            matches!(call.work, EventWork::Delete { .. })
        };
        let item = self.world.server.items.get(&self.name);
        let is_off = item.is_none_or(|item| {
            self.about == About::Occurrence && item.own.get(&SECOND) == Some(&None)
        });
        !is_off
            && !waiting.iter().any(is_deleted)
            && store.open_event(self.event, None).await.unwrap().is_some()
    }

    /// Does it, and says whether the user was asked about what others wrote, and said yes.
    async fn turn(&mut self, turn: Turn) -> bool {
        let waiting = self.world.store.waiting_items().await.unwrap();
        let store = &self.world.store;
        match turn {
            Turn::Mine(work) => {
                if self.written < 4 && self.is_open().await {
                    self.change(work).await;
                }
            }
            Turn::Theirs if self.has_theirs() => {}
            Turn::Theirs if self.about == About::Occurrence => {
                self.elsewhere(Theirs::OccurrenceTitle);
            }
            Turn::Theirs => self.elsewhere(Theirs::Title),
            Turn::Beside(Theirs::CalledOff) if self.about == About::Occurrence => {}
            Turn::Beside(theirs) => self.elsewhere(theirs),
            Turn::Read => self.world.sync().await,
            Turn::Count => self.world.count().await,
            Turn::Ask(which, fate) => {
                self.is_unheard |= fate == Fate::LostAnswer;
                let is_refused = fate == Fate::Refused;
                self.world.ask(which, fate).await;
                if is_refused && self.is_unheard {
                    self.world.server.cannot_be_told(&self.name);
                }
            }
            Turn::Yes => {
                let one = waiting
                    .into_iter()
                    .find(|one| one.state == ItemState::Question);
                let Some(one) = one.filter(|_| self.world.server.items.contains_key(&self.name))
                else {
                    return false;
                };
                let is_of_others = one.problem.as_deref() == Some(HIDDEN.1);
                self.world.keep_mine(&one).await;
                return is_of_others;
            }
            Turn::Stop(which, asks) => {
                let Some(one) = waiting.get(which) else {
                    return false;
                };
                if one.state == ItemState::Ready && which == 0 {
                    let why = "something else".to_owned();
                    if asks {
                        store.item_change_question(one.id, why).await.unwrap();
                    } else {
                        store.item_change_failed(one.id, why).await.unwrap();
                    }
                    if self.is_unheard {
                        self.world.server.cannot_be_told(&self.name);
                    }
                }
            }
            Turn::Replace(which) => {
                let one = waiting.into_iter().nth(which);
                // What asks about others is answered by yes.
                if let Some(one) = one.filter(|one| one.problem.as_deref() != Some(HIDDEN.1)) {
                    let now = store.item_kept(one.id).await.unwrap();
                    let replaced = store.replace_item_change(one.id, one.call, now).await;
                    replaced.unwrap();
                }
            }
            Turn::LetGo(which) => {
                if let Some(one) = waiting.get(which) {
                    store.let_item_change_go(one.id).await.unwrap();
                }
            }
            Turn::Undo => {
                if let Some(one) = waiting.last() {
                    store.undo_item_step(one.step).await.unwrap();
                }
            }
        }
        false
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 400,
        failure_persistence: None,
        max_shrink_iters: 1000,
        ..ProptestConfig::default()
    })]

    /// However changes end, and whatever else is asked: a title of somebody else that was never on the user's screen is not gone before they said
    /// yes to that.
    #[test]
    fn what_was_never_seen_is_never_gone(
        kind in kind(),
        about in about(),
        turns in proptest::collection::vec(turn(), 3..16),
    ) {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let gone = runtime.block_on(async {
            let mut scene = Scene::new(kind, about).await;
            let mut is_unseen = false;
            for turn in turns {
                let was_there = scene.has_theirs();
                let is_agreed = scene.turn(turn).await;
                let is_there = scene.has_theirs();
                is_unseen = (is_unseen || (is_there && !was_there)) && !is_agreed;
                let rows = scene.world.view().await;
                is_unseen &= rows.iter().all(|row| row.title.as_str() != "theirs");
                if is_unseen && !is_there {
                    return Some(scene.states().await);
                }
            }
            None
        });
        prop_assert!(gone.is_none(), "gone, never seen: {gone:?}");
    }
}

/// Who saw it with the first of their changes and said yes is not asked again with each later one of the same.
/// The title was changed there, nobody heard so, and the next attempt was refused. The deletion after it meets a version that nobody here knows:
/// the user is asked, and nothing goes unseen.
#[tokio::test]
async fn a_deletion_after_a_change_that_was_done_unheard_asks() {
    for kind in KINDS {
        for about in ABOUT {
            let mut scene = Scene::new(kind, about).await;
            for turn in [
                Turn::Mine(Work::Title),
                Turn::Ask(0, Fate::LostAnswer),
                Turn::Stop(0, false),
                Turn::Mine(Work::Delete),
                Turn::Ask(0, Fate::Fine),
            ] {
                scene.turn(turn).await;
            }
            let states = scene.states().await;
            assert!(
                scene.world.server.items.contains_key(&scene.name),
                "{kind:?} {about:?}: {states:?}"
            );
        }
    }
}

#[tokio::test]
async fn a_yes_is_one_for_the_later_changes_of_the_same_too() {
    for kind in KINDS {
        for about in ABOUT {
            let what = format!("{kind:?} {about:?}");
            let mut scene = Scene::with_theirs_hidden(kind, about, Some(Work::Time)).await;
            scene.change(Work::Title).await;
            let mut questions = 0;
            loop {
                scene.ask_all().await;
                let waiting = scene.world.store.waiting_items().await.unwrap();
                let Some(one) = waiting
                    .into_iter()
                    .find(|one| one.state == ItemState::Question)
                else {
                    break;
                };
                questions += 1;
                assert!(questions < 5, "{what}: {one:#?}");
                scene.world.keep_mine(&one).await;
            }
            assert_eq!(scene.states().await, [], "{what}");
            // A list of this server says nothing of the words of an occurrence. They are read with the question, for the first time, and nobody
            // can tell since when they are there: so each asks.
            let has_new_words = (kind, about) == (Kind::There, About::Occurrence);
            assert_eq!(questions, if has_new_words { 3 } else { 1 }, "{what}");
        }
    }
}
