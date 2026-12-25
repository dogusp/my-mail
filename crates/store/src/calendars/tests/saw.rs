//! Several changes of the same wait, and somebody else writes something before, between and after them: what they wrote is never gone without
//! a question. That it is not is looked at by [`World::ask`], whenever a call reaches the server.

use my_mail_model::{
    EventKind, EventNews, EventOutcome, EventSaved, EventSeen, EventWish, EventWork, Kept,
    OccurrenceKey, RemoteId, StoredEvent, Told,
};
use proptest::prelude::*;

use super::super::*;
use super::cases::{act, ask, end, one_event};
use super::world::{Fate, Kind, World, key, time};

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
