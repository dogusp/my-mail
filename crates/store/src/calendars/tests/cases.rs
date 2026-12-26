//! What has to be so in particular: each rule of the calendars once by itself.

use my_mail_model::{
    Answer, CalendarCall, CalendarOutcome, CalendarWork, Day, EventCall, EventDraft, EventId,
    EventKind, EventNews, EventOutcome, EventRecord, EventSaved, EventSeen, EventTime, EventWish,
    EventWork, ItemChangeId, Kept, MoveCall, MoveOutcome, OccurrenceRow, OccurrenceTime, RemoteId,
    Rgb, StoredEvent, Telling, Timestamp, Told,
};

use super::super::*;
use super::world::{
    DAY, DAYS, Fate, Item, Kind, World, calendar_record, id, key, moment, record, span, time,
    window,
};

pub(super) async fn one_event(
    kind: Kind,
    title: &str,
    start: i64,
    repeats: Option<(i64, i64)>,
) -> (World, String) {
    let mut world = World::new(kind).await;
    let name = world.server.create(Item::new(0, title, start, repeats));
    world.sync().await;
    world.count().await;
    (world, name)
}

/// The event on the screen with this title.
pub(super) async fn shown(world: &World, title: &str) -> ViewRow {
    let rows = world.view().await;
    let found = rows.into_iter().find(|row| row.title.as_str() == title);
    found.unwrap_or_else(|| panic!("{title} is not on the screen"))
}

pub(super) fn change(name: &str, title: &str) -> EventWork {
    EventWork::Change {
        seen: EventSeen {
            id: id(name),
            occurrence: None,
        },
        wish: Box::new(EventWish {
            title: Some(title.to_owned()),
            ..EventWish::default()
        }),
        loses: Box::default(),
    }
}

pub(super) fn delete(name: &str) -> EventWork {
    EventWork::Delete {
        seen: EventSeen {
            id: id(name),
            occurrence: None,
        },
        note: String::new(),
    }
}

/// The user does something with a stored event.
pub(super) async fn act(
    world: &mut World,
    calendar: usize,
    event: EventId,
    work: EventWork,
) -> i64 {
    let call = world.event_call(calendar, work);
    match world.add(call, Some(event), None).await {
        ItemsAdded::Step(step) => step,
        other => panic!("{other:?}"),
    }
}

pub(super) async fn only(world: &World) -> WaitingItem {
    let mut waiting = world.store.waiting_items().await.unwrap();
    assert_eq!(waiting.len(), 1);
    waiting.remove(0)
}

pub(super) fn calendar_work(world: &mut World, work: CalendarWork) -> ItemCall {
    ItemCall::Calendar(CalendarCall {
        work,
        at: world.tick(),
    })
}

fn remove(calendar: &str) -> CalendarWork {
    CalendarWork::Delete {
        calendar: id(calendar),
    }
}

pub(super) async fn names(world: &World) -> Vec<String> {
    let calendars = world.store.calendars().await.unwrap();
    calendars
        .into_iter()
        .map(|one| one.record.calendar.name)
        .filter(|name| name != "far")
        .collect()
}

pub(super) async fn ask(world: &World, change: ItemChangeId) -> AskedItem {
    let now = Timestamp::from_unix_millis(world.now + 100);
    world
        .store
        .ask_item_change(change, now)
        .await
        .unwrap()
        .unwrap()
}

pub(super) async fn end(world: &World, change: ItemChangeId, outcome: ItemOutcome) -> ItemEnd {
    let now = Timestamp::from_unix_millis(world.now + 100);
    world
        .store
        .item_change_done(change, outcome, None, now)
        .await
        .unwrap()
}

// The list of calendars.

#[tokio::test]
async fn how_a_calendar_looks_here_outlives_the_servers_list() {
    let world = World::new(Kind::Apart).await;
    let look = CalendarLook {
        is_hidden: true,
        own_colour: Some(Rgb([1, 2, 3])),
        own_shape: Some(4),
    };
    world
        .store
        .set_calendar_look(world.calendars[1], look)
        .await
        .unwrap();
    let mut other = calendar_record("other", false);
    other.calendar.name = "Renamed".to_owned();
    let list = vec![
        other,
        calendar_record("main", true),
        calendar_record("third", false),
    ];
    world
        .store
        .put_calendars(world.account, list, 0, moment(1))
        .await
        .unwrap();
    assert_eq!(names(&world).await, ["Renamed", "main", "third"]);
    let there = &world.store.calendars().await.unwrap()[0];
    assert_eq!(there.id, world.calendars[1]);
    assert!(there.is_hidden && !there.is_opened && !there.waits && !there.is_going);
    assert_eq!(
        (there.own_colour, there.own_shape),
        (Some(Rgb([1, 2, 3])), Some(4))
    );
}

#[tokio::test]
async fn a_list_that_names_only_a_part_takes_nothing_away() {
    let world = World::new(Kind::Apart).await;
    let main = || vec![calendar_record("main", true)];
    world
        .store
        .put_calendars(world.account, main(), 1, moment(1))
        .await
        .unwrap();
    assert_eq!(names(&world).await, ["main", "other"]);
    world
        .store
        .put_calendars(world.account, main(), 0, moment(1))
        .await
        .unwrap();
    assert_eq!(names(&world).await, ["main"]);
}

/// A colleague stops sharing: that is not an account that was removed. What the user did there failed, and is shown.
#[tokio::test]
async fn a_change_in_a_shared_calendar_that_vanished_is_shown_as_failed() {
    let (mut world, _) = one_event(Kind::Apart, "mine", 10, None).await;
    let shared = world
        .store
        .open_calendar(world.account, calendar_record("colleague", false))
        .await
        .unwrap();
    world.server.calendars.push("colleague".to_owned());
    world.calendars.push(shared);
    world
        .store
        .put_calendar_window(shared, window(-10, DAYS, true), moment(0))
        .await
        .unwrap();
    world.create(3, "for them", 12, None).await;
    let list = ["main", "other"].map(|name| calendar_record(name, name == "main"));
    // It is in no list, so no list takes it away.
    world
        .store
        .put_calendars(world.account, list.to_vec(), 0, moment(1))
        .await
        .unwrap();
    assert_eq!(names(&world).await, ["main", "other", "colleague"]);
    assert!(
        !world.store.close_calendar(shared).await.unwrap(),
        "a change waits in it"
    );
    world
        .store
        .calendar_is_gone(shared, moment(2))
        .await
        .unwrap();
    assert_eq!(names(&world).await, ["main", "other"]);
    let failed = only(&world).await;
    assert_eq!(failed.state, ItemState::Failed);
    assert_eq!(failed.problem.as_deref(), Some(CALENDAR_GONE));
    let open = world
        .store
        .open_event(failed.event.unwrap(), None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        open.event.title.as_str(),
        "for them",
        "the user's words are still there"
    );
    assert_eq!(world.store.items_to_ask(moment(100)).await.unwrap(), []);
    assert!(world.store.let_item_change_go(failed.id).await.unwrap());
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
    assert_eq!(
        world.store.calendar_windows(shared).await.unwrap(),
        [],
        "nothing of it is left"
    );
    assert_eq!(world.screen().await.len(), 1);
}

#[tokio::test]
async fn an_opened_calendar_is_closed_and_the_accounts_own_are_not() {
    let world = World::new(Kind::Apart).await;
    let shared = calendar_record("colleague", false);
    let shared = world
        .store
        .open_calendar(world.account, shared)
        .await
        .unwrap();
    assert!(world.store.calendars().await.unwrap()[2].is_opened);
    assert!(
        !world
            .store
            .close_calendar(world.calendars[1])
            .await
            .unwrap()
    );
    assert!(world.store.close_calendar(shared).await.unwrap());
    assert!(!world.store.close_calendar(shared).await.unwrap());
}

/// A calendar and an event in it, both made before the server has either.
#[tokio::test]
async fn an_event_in_a_new_calendar_waits_for_it_and_follows_its_id() {
    for is_listed_first in [false, true] {
        let mut world = World::new(Kind::Apart).await;
        let garden = CalendarWork::Create {
            key: world.key(),
            name: "Garden".to_owned(),
            colour: None,
            known: Vec::new(),
        };
        let call = calendar_work(&mut world, garden);
        world.add(call, None, None).await;
        let made = world.store.calendars().await.unwrap()[2].clone();
        assert!(made.waits);
        world
            .server
            .calendars
            .push(made.record.calendar.id.as_str().to_owned());
        world.calendars.push(made.id);
        world.create(3, "seeds", 10, None).await;
        world.count().await;
        assert_eq!(world.screen().await, [(3, "seeds".to_owned(), 10)]);
        let due = world.store.items_to_ask(moment(0)).await.unwrap();
        assert_eq!(due.len(), 1, "the event has to wait for its calendar");
        ask(&world, due[0].id).await;
        let mut saved = calendar_record("server-side", false);
        saved.calendar.name = "Garden".to_owned();
        if is_listed_first {
            let list = vec![
                calendar_record("main", true),
                calendar_record("other", false),
                saved.clone(),
            ];
            world
                .store
                .put_calendars(world.account, list, 0, moment(1))
                .await
                .unwrap();
        }
        let outcome = CalendarOutcome::Saved {
            calendar: Box::new(saved),
            is_as_wished: true,
        };
        assert_eq!(
            end(&world, due[0].id, ItemOutcome::Calendar(outcome)).await,
            ItemEnd::Over
        );
        let calendars = world.store.calendars().await.unwrap();
        assert_eq!(calendars.len(), 4);
        assert_eq!(calendars[2].id, made.id);
        assert!(!calendars[2].waits);
        let ItemCall::Event(call) = only(&world).await.call else {
            panic!()
        };
        assert_eq!(call.calendar, id("server-side"));
        assert_eq!(world.store.items_to_ask(moment(0)).await.unwrap().len(), 1);
        assert_eq!(world.screen().await, [(3, "seeds".to_owned(), 10)]);
    }
}

#[tokio::test]
async fn a_calendar_that_was_never_made_goes_with_everything_in_it() {
    let mut world = World::new(Kind::Apart).await;
    let garden = CalendarWork::Create {
        key: world.key(),
        name: "Garden".to_owned(),
        colour: Some(Rgb([9, 9, 9])),
        known: Vec::new(),
    };
    let call = calendar_work(&mut world, garden);
    world.add(call, None, None).await;
    let made = world.store.calendars().await.unwrap()[2].clone();
    assert_eq!(made.record.calendar.colour, Some(Rgb([9, 9, 9])));
    world
        .server
        .calendars
        .push(made.record.calendar.id.as_str().to_owned());
    world.create(3, "seeds", 10, None).await;
    let maker = world.store.waiting_items().await.unwrap()[0].id;
    world
        .store
        .item_change_failed(maker, "no".to_owned())
        .await
        .unwrap();
    assert_eq!(world.store.items_to_ask(moment(9)).await.unwrap(), []);
    assert!(world.store.let_item_change_go(maker).await.unwrap());
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
    assert_eq!(names(&world).await, ["main", "other"]);
}

#[tokio::test]
async fn a_calendar_that_is_renamed_shows_the_new_name_at_once() {
    let mut world = World::new(Kind::Apart).await;
    let rename = CalendarWork::Change {
        calendar: id("other"),
        name: Some("Club".to_owned()),
        colour: Some(Rgb([5, 6, 7])),
    };
    let call = calendar_work(&mut world, rename);
    world.add(call, None, None).await;
    let shown = world.store.calendars().await.unwrap()[1].clone();
    assert_eq!(shown.record.calendar.name, "Club");
    assert_eq!(shown.record.calendar.colour, Some(Rgb([5, 6, 7])));
    assert!(world.ask(0, Fate::Fine).await);
    let shown = world.store.calendars().await.unwrap()[1].clone();
    assert_eq!(
        (shown.record.calendar.name.as_str(), shown.waits),
        ("Club", false)
    );
}

/// What the question before deleting is made of, and the order: first what was done in it, then the calendar.
#[tokio::test]
async fn a_calendar_is_deleted_after_everything_that_waits_in_it() {
    let mut world = World::new(Kind::Apart).await;
    world.server.create(Item::new(1, "over", -50, None));
    world.server.create(Item::new(1, "course", 5, Some((1, 5))));
    let single = world.server.create(Item::new(1, "dinner", 3, None));
    world.sync().await;
    world.count().await;
    let event = shown(&world, "dinner").await.event;
    act(&mut world, 1, event, change(&single, "supper")).await;
    let there = world
        .store
        .calendar_contents(world.calendars[1], moment(1))
        .await
        .unwrap();
    assert_eq!((there.events, there.is_all, there.changes), (3, true, 1));
    assert_eq!(there.next.unwrap().title.as_str(), "supper");
    assert_eq!((there.invited.len(), there.invited_count), (0, 0));
    let call = calendar_work(&mut world, remove("other"));
    world.add(call, None, None).await;
    assert!(world.store.calendars().await.unwrap()[1].is_going);
    // Nothing new can be begun in it.
    assert_eq!(world.create(1, "too late", 5, None).await, ItemsAdded::Gone);
    let call = world.event_call(1, delete(&single));
    assert_eq!(world.add(call, Some(event), None).await, ItemsAdded::Gone);
    let due = world.store.items_to_ask(moment(0)).await.unwrap();
    assert_eq!(due.len(), 1);
    assert!(matches!(due[0].call, ItemCall::Event(_)));
    assert!(world.ask(0, Fate::Fine).await);
    assert!(world.ask(0, Fate::Fine).await);
    assert_eq!(names(&world).await, ["main"]);
    assert_eq!(world.screen().await, []);
    world.check().await;
}

#[tokio::test]
async fn whom_a_deleted_calendar_would_call_off_is_counted_once_for_each_series() {
    let mut world = World::new(Kind::Apart).await;
    let mut news = Vec::new();
    for number in 0..5 {
        let mut event = record(
            &id(&format!("m{number}")),
            &format!("meeting {number}"),
            10 + number,
            EventKind::Single,
        );
        event.is_own = number != 1;
        event.people = record_people();
        news.push(EventNews::Event(Box::new(StoredEvent {
            event,
            kept: Some(Kept::new("k".to_owned())),
            kept_with: None,
        })));
    }
    page(&mut world, 1, news, 0).await;
    let there = world
        .store
        .calendar_contents(world.calendars[1], moment(10))
        .await
        .unwrap();
    assert_eq!(there.invited_count, 4);
    let titles: Vec<_> = there
        .invited
        .iter()
        .map(|one| one.title.as_str().to_owned())
        .collect();
    assert_eq!(titles, ["meeting 0", "meeting 2", "meeting 3"]);
    let later = world
        .store
        .calendar_contents(world.calendars[1], moment(13))
        .await
        .unwrap();
    assert_eq!((later.events, later.invited_count), (5, 2));
}

fn record_people() -> Vec<my_mail_model::Invited> {
    vec![my_mail_model::Invited {
        who: crate::testing::person("Ada"),
        kind: my_mail_model::AttendeeKind::Required,
        answer: Answer::None,
        note: String::new(),
        proposes: None,
    }]
}

async fn page(world: &mut World, calendar: usize, news: Vec<EventNews>, unnamed: u32) {
    let window = world
        .store
        .calendar_windows(world.calendars[calendar])
        .await
        .unwrap()[0]
        .id;
    let page = CalendarPage {
        news,
        cursor: "d0".to_owned(),
        is_full: true,
        begins: true,
        unnamed: unnamed.try_into().unwrap(),
        has_more: false,
        stuck: Vec::new(),
    };
    let now = world.tick();
    assert!(
        world
            .store
            .apply_calendar_page(window, page, now)
            .await
            .unwrap()
    );
}

// Changes.

#[tokio::test]
async fn undo_takes_a_step_back_until_it_was_asked_for() {
    let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    let call = world.event_call(0, change(&name, "brunch"));
    let ItemsAdded::Step(step) = world.add(call, Some(event), Some(moment(5))).await else {
        panic!()
    };
    assert_eq!(only(&world).await.state, ItemState::Held);
    // A minute before.
    let early = Timestamp::from_unix_millis(moment(5).unix_millis() - 60_000);
    assert_eq!(world.store.items_to_ask(early).await.unwrap(), []);
    assert_eq!(world.store.items_to_ask(moment(5)).await.unwrap().len(), 1);
    assert_eq!(shown(&world, "brunch").await.waits, Waits::ToBeSaved);
    assert!(world.store.undo_item_step(step).await.unwrap());
    assert_eq!(shown(&world, "lunch").await.waits, Waits::Nothing);
    assert!(
        !world.store.undo_item_step(step).await.unwrap(),
        "it is not there any more"
    );

    let step = act(&mut world, 0, event, change(&name, "brunch")).await;
    let asked = only(&world).await.id;
    ask(&world, asked).await;
    assert!(
        !world.store.undo_item_step(step).await.unwrap(),
        "the request is out"
    );
}

/// Nothing is held for so long: the clock was ahead then, and is right again. The same goes for what was put off.
#[tokio::test]
async fn a_clock_that_was_set_ahead_holds_no_item() {
    let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    let call = world.event_call(0, change(&name, "brunch"));
    let year = 365 * 24;
    world.add(call, Some(event), Some(moment(year))).await;
    let ready = world.store.items_to_ask(moment(5)).await.unwrap();
    assert_eq!(ready.len(), 1);
    // It stays so: the date is gone, not only passed over.
    assert_eq!(only(&world).await.due_at, Some(moment(5)));
    let id = ready[0].id;
    let asked = world.store.ask_item_change(id, moment(5)).await.unwrap();
    assert!(asked.is_some());
    let again = |until| {
        let problem = Some("busy".to_owned());
        world.store.item_change_again(id, until, problem, false)
    };
    again(moment(year)).await.unwrap();
    assert_eq!(world.store.items_to_ask(moment(5)).await.unwrap().len(), 1);
    let asked = world.store.ask_item_change(id, moment(5)).await.unwrap();
    assert!(asked.is_some());
    // An hour, or a day, is what a server may ask for. It is not asked early, also when the clock is set right by some minutes meanwhile.
    let early = Timestamp::from_unix_millis(moment(5).unix_millis() - 10 * 60_000);
    for hours in [1, 24] {
        again(moment(5 + hours)).await.unwrap();
        for now in [early, moment(5), moment(4 + hours)] {
            assert_eq!(world.store.items_to_ask(now).await.unwrap(), []);
        }
        assert_eq!(only(&world).await.retry_at, Some(moment(5 + hours)));
        let due = world.store.items_to_ask(moment(5 + hours)).await.unwrap();
        assert_eq!(due.len(), 1);
        let asked = world.store.ask_item_change(id, moment(5 + hours)).await;
        assert!(asked.unwrap().is_some());
    }
}

#[tokio::test]
async fn what_a_later_change_goes_by_cannot_be_undone_alone() {
    let mut world = World::new(Kind::Apart).await;
    let ItemsAdded::Step(step) = world.create(0, "new", 10, None).await else {
        panic!()
    };
    world.count().await;
    let row = shown(&world, "new").await;
    let open = world
        .store
        .open_event(row.event, None)
        .await
        .unwrap()
        .unwrap();
    act(
        &mut world,
        0,
        row.event,
        change(open.event.id.as_str(), "newer"),
    )
    .await;
    assert!(!world.store.undo_item_step(step).await.unwrap());
    assert_eq!(world.screen().await, [(0, "newer".to_owned(), 10)]);
}

/// Several things at once are stored whole or not at all.
#[tokio::test]
async fn a_step_with_one_change_that_cannot_be_is_not_stored() {
    let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
    let calls =
        [change(&name, "brunch"), change("nobody", "x")].map(|work| world.event_call(0, work));
    let changes = calls
        .map(|call| NewItemChange {
            account: world.account,
            call,
            kept: Some(Kept::new("k".to_owned())),
        })
        .to_vec();
    assert_eq!(
        world.store.add_item_changes(changes, None).await.unwrap(),
        ItemsAdded::Gone
    );
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
    assert_eq!(
        world
            .store
            .add_item_changes(Vec::new(), None)
            .await
            .unwrap(),
        ItemsAdded::Gone
    );
}

#[tokio::test]
async fn a_failed_change_keeps_the_users_words_and_is_the_same_call_when_it_is_tried_again() {
    let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, change(&name, "brunch")).await;
    let waiting = only(&world).await.id;
    let first = ask(&world, waiting).await;
    assert_eq!(first.last_at, None);
    world
        .store
        .item_change_failed(waiting, "over quota".to_owned())
        .await
        .unwrap();
    assert_eq!(shown(&world, "brunch").await.waits, Waits::Failed);
    assert_eq!(only(&world).await.problem.as_deref(), Some("over quota"));
    world.restart().await;
    world.store.retry_item_change(waiting).await.unwrap();
    assert_eq!(shown(&world, "brunch").await.waits, Waits::ToBeSaved);
    let again = ask(&world, waiting).await;
    assert_eq!((again.call, again.kept), (first.call, first.kept));
    assert!(
        again.last_at.is_some(),
        "whether it arrived the first time has to be asked"
    );
    // On its way it is neither let go nor replaced.
    assert!(!world.store.let_item_change_go(waiting).await.unwrap());
}

/// What would take something away is not shown as done when it did not work.
#[tokio::test]
async fn an_event_whose_deletion_failed_is_there_again() {
    let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, delete(&name)).await;
    assert_eq!(world.screen().await, []);
    let waiting = only(&world).await.id;
    world
        .store
        .item_change_failed(waiting, "no".to_owned())
        .await
        .unwrap();
    assert_eq!(shown(&world, "lunch").await.waits, Waits::Failed);
}

#[tokio::test]
async fn the_users_answer_to_a_question_is_a_call_of_its_own() {
    let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, change(&name, "brunch")).await;
    let waiting = only(&world).await.id;
    let call = world.event_call(0, change(&name, "dinner"));
    let kept = Some(Kept::new("seen".to_owned()));
    ask(&world, waiting).await;
    assert!(
        !world
            .store
            .replace_item_change(waiting, call.clone(), kept.clone())
            .await
            .unwrap()
    );
    let elsewhere = ItemOutcome::Event(EventOutcome::ChangedElsewhere(Vec::new()));
    assert_eq!(end(&world, waiting, elsewhere).await, ItemEnd::Question);
    assert_eq!(shown(&world, "brunch").await.waits, Waits::Question);
    assert_eq!(world.store.items_to_ask(moment(100)).await.unwrap(), []);
    assert!(
        world
            .store
            .replace_item_change(waiting, call.clone(), kept.clone())
            .await
            .unwrap()
    );
    assert_eq!(shown(&world, "dinner").await.waits, Waits::ToBeSaved);
    let due = only(&world).await.id;
    let asked = ask(&world, due).await;
    assert_eq!((asked.call, asked.kept), (call, kept));
    // The one before it was asked for, so this one is looked for first.
    assert!(asked.last_at.is_some());
}

/// A meeting of a whole series was changed by the time it was sent: nothing was written, what the server has now is kept, and the user is
/// asked.
#[tokio::test]
async fn what_would_be_lost_by_now_is_a_question() {
    let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, change(&name, "brunch")).await;
    let waiting = only(&world).await.id;
    ask(&world, waiting).await;
    let theirs = event_news(&name, "theirs");
    let outcome = ItemOutcome::Event(EventOutcome::WouldLose(vec![theirs]));
    assert_eq!(end(&world, waiting, outcome).await, ItemEnd::Question);
    let asks = only(&world).await;
    assert_eq!(asks.state, ItemState::Question);
    assert_eq!(asks.problem.as_deref(), Some(crate::LOSES_SOMETHING));
    assert_eq!(world.store.items_to_ask(moment(100)).await.unwrap(), []);
    // The wish is still shown, and without it there is what the server said.
    assert_eq!(shown(&world, "brunch").await.waits, Waits::Question);
    assert!(world.store.let_item_change_go(waiting).await.unwrap());
    assert_eq!(shown(&world, "theirs").await.event, event);
}

fn event_news(name: &str, title: &str) -> EventNews {
    EventNews::Event(Box::new(StoredEvent {
        event: record(&id(name), title, 10, EventKind::Single),
        kept: Some(Kept::new("newer".to_owned())),
        kept_with: None,
    }))
}

/// The client refused it before anything went out: there is nothing to look for, and nobody is warned of mail that never left.
#[tokio::test]
async fn what_was_refused_before_it_was_sent_is_something_new() {
    let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    let mut call = world.event_call(0, change(&name, "brunch"));
    if let ItemCall::Event(call) = &mut call {
        call.telling = Telling::People;
    }
    world.add(call.clone(), Some(event), None).await;
    let waiting = only(&world).await.id;
    ask(&world, waiting).await;
    assert!(only(&world).await.told.invited, "it can be on its way");
    let question = world.store.item_change_not_sent(waiting, "who".to_owned());
    question.await.unwrap();
    assert_eq!(only(&world).await.told, ToldGuests::default());
    let kept = Some(Kept::new("seen".to_owned()));
    let replaced = world.store.replace_item_change(waiting, call, kept).await;
    assert!(replaced.unwrap());
    assert_eq!(ask(&world, waiting).await.last_at, None);
}

#[tokio::test]
async fn a_request_without_an_answer_waits_for_its_time() {
    let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, change(&name, "brunch")).await;
    let waiting = only(&world).await.id;
    ask(&world, waiting).await;
    world
        .store
        .item_change_again(waiting, moment(7), Some("offline".to_owned()), false)
        .await
        .unwrap();
    assert_eq!(world.store.items_to_ask(moment(6)).await.unwrap(), []);
    assert_eq!(
        world
            .store
            .ask_item_change(waiting, moment(6))
            .await
            .unwrap(),
        None
    );
    let due = world.store.items_to_ask(moment(7)).await.unwrap();
    assert!(due[0].is_open && !due[0].has_to_be_planned);
}

pub(super) fn to_other(world: &mut World, name: &str) -> ItemCall {
    ItemCall::Move(MoveCall {
        from: id("main"),
        event: id(name),
        account: None,
        to: id("other"),
        key: world.key(),
        telling: Telling::Nobody,
        called_off: None,
        at: world.tick(),
    })
}

/// A stage of a move is over: the next one was never asked for, and what is kept for it is on the disk with that.
#[tokio::test]
async fn a_move_that_goes_on_begins_its_next_stage_untried() {
    let (mut world, name) = one_event(Kind::Files, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    let call = to_other(&mut world, &name);
    world.add(call.clone(), Some(event), None).await;
    assert_eq!(world.screen().await, [(1, "lunch".to_owned(), 10)]);
    // While it moves, nothing else is done with it.
    let other = world.event_call(0, change(&name, "brunch"));
    assert_eq!(
        world.add(other, Some(event), None).await,
        ItemsAdded::StillMoving
    );
    let waiting = only(&world).await.id;
    ask(&world, waiting).await;
    world
        .store
        .item_change_again(waiting, moment(0), None, false)
        .await
        .unwrap();
    assert!(ask(&world, waiting).await.last_at.is_some());
    let next = MoveOutcome::GoesOn(Kept::new("second".to_owned()));
    assert_eq!(
        end(&world, waiting, ItemOutcome::Move(next)).await,
        ItemEnd::GoesOn
    );
    world.restart().await;
    assert!(!world.store.items_to_ask(moment(0)).await.unwrap()[0].is_open);
    let asked = ask(&world, waiting).await;
    assert_eq!(asked.call, call);
    assert_eq!(asked.last_at, None);
    assert_eq!(asked.kept.unwrap().as_str(), "second");
}

/// The event is in both calendars: tried again, it is the very same move, as far as it came.
#[tokio::test]
async fn a_move_that_left_both_goes_on_as_the_same_one() {
    let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    let call = to_other(&mut world, &name);
    world.add(call, Some(event), None).await;
    let waiting = only(&world).await.id;
    let first = ask(&world, waiting).await;
    let next = MoveOutcome::GoesOn(Kept::new("second".to_owned()));
    end(&world, waiting, ItemOutcome::Move(next)).await;
    ask(&world, waiting).await;
    let both = ItemOutcome::Move(MoveOutcome::BothStay(Vec::new()));
    assert_eq!(end(&world, waiting, both).await, ItemEnd::Failed);
    world.restart().await;
    let stopped = only(&world).await;
    assert_eq!(stopped.state, ItemState::Failed);
    assert_eq!(stopped.problem.as_deref(), Some(BOTH_STAY));
    world.store.retry_item_change(waiting).await.unwrap();
    let again = ask(&world, waiting).await;
    assert_eq!(again.call, first.call);
    assert_eq!(again.kept.unwrap().as_str(), "second");
    assert!(again.last_at.is_some());
}

/// Which days stopped a move is known after a restart, and what is done with the event since goes on once the user let the move go.
#[tokio::test]
async fn a_move_that_stopped_names_the_days_and_holds_nobody_off() {
    let (mut world, name) = one_event(Kind::Apart, "daily", 10, Some((1, 5))).await;
    let event = shown(&world, "daily").await.event;
    let mut apart = change(&name, "exam");
    if let EventWork::Change { seen, .. } = &mut apart {
        seen.occurrence = Some(key(10 + 24));
    }
    act(&mut world, 0, event, apart).await;
    let exam = only(&world).await.id;
    ask(&world, exam).await;
    let kind = EventKind::Occurrence {
        series: id(&name),
        key: key(10 + 24),
        differs: true,
    };
    let part = id(&format!("{name}@{}", 10 + 24));
    let done = EventOutcome::Done(EventSaved {
        news: vec![EventNews::Event(Box::new(StoredEvent {
            event: record(&part, "exam", 10 + 24, kind),
            kept: Some(Kept::new("k".to_owned())),
            kept_with: None,
        }))],
        told: Told::Nobody,
        is_as_wished: true,
    });
    end(&world, exam, ItemOutcome::Event(done)).await;
    world.count().await;
    let exam = shown(&world, "exam").await.event;

    let call = to_other(&mut world, &name);
    world.add(call, Some(event), None).await;
    let waiting = only(&world).await;
    assert_eq!(waiting.begun_at, None);
    assert_eq!(waiting.moves, [event, exam]);
    ask(&world, waiting.id).await;
    let begun_at = only(&world).await.begun_at;
    assert_eq!(begun_at, Some(Timestamp::from_unix_millis(world.now + 100)));
    // The server is away for hours. Trying again doesn't begin it anew.
    for hours in 1..4 {
        let at = Timestamp::from_unix_millis(world.now + 100 + hours * 3_600_000);
        let away = Some("Server".to_owned());
        let again = world.store.item_change_again(waiting.id, at, away, false);
        assert_eq!(again.await.unwrap(), Some(ItemState::Ready));
        let asked = world.store.ask_item_change(waiting.id, at).await.unwrap();
        assert!(asked.unwrap().last_at.is_some());
        assert_eq!(only(&world).await.begun_at, begun_at);
    }
    let off = vec![key(10 + 48), key(10 + 72)];
    let stops = ItemOutcome::Move(MoveOutcome::WouldComeBack(off.clone()));
    assert_eq!(end(&world, waiting.id, stops).await, ItemEnd::Question);
    world.restart().await;
    let stopped = only(&world).await;
    let problem = stopped.problem.as_deref().unwrap();
    assert_eq!(would_come_back(problem), Some(off));
    assert_eq!(stopped.begun_at, begun_at);
    // What the user knows of it going on for long outlives a restart, and doesn't become less.
    assert_eq!(only(&world).await.late_told, None);
    for (told, then) in [
        (LateTold::Said, LateTold::Said),
        (LateTold::Known, LateTold::Known),
        (LateTold::Said, LateTold::Known),
    ] {
        world.store.note_late(waiting.id, told).await.unwrap();
        world.restart().await;
        assert_eq!(only(&world).await.late_told, Some(then));
    }
    // It is where it was, and can be changed there.
    act(&mut world, 0, event, change(&name, "weekly")).await;
    let due = world.store.items_to_ask(moment(100)).await.unwrap();
    assert_eq!(due, []);
    assert!(world.store.let_item_change_go(waiting.id).await.unwrap());
    let due = world.store.items_to_ask(moment(100)).await.unwrap();
    assert_eq!(due.len(), 1);
}

#[test]
fn the_days_that_would_come_back_are_read_as_they_were_written() {
    let day = my_mail_model::OccurrenceKey::Day(Day::from_epoch_days(20_830).unwrap());
    let word = format!("would_come_back {day}");
    assert_eq!(would_come_back(&word), Some(vec![day]));
    assert_eq!(would_come_back(&format!("{word} what")), Some(vec![day]));
    assert_eq!(would_come_back("would_come_back"), Some(Vec::new()));
    assert_eq!(would_come_back("would_come_back_later"), None);
    assert_eq!(would_come_back("changed_elsewhere"), None);
}

#[tokio::test]
async fn what_is_still_to_be_done_after_a_change_is_stored_with_its_outcome() {
    let (mut world, name) = one_event(Kind::Files, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, delete(&name)).await;
    let waiting = only(&world).await.id;
    let done = || {
        ItemOutcome::Event(EventOutcome::Done(EventSaved {
            news: vec![EventNews::Removed(id(&name))],
            told: Told::ByMail,
            is_as_wished: true,
        }))
    };
    let guests = Some("mail".to_owned());
    let store = &world.store;
    assert_eq!(
        store
            .item_change_done(waiting, done(), guests.clone(), moment(3))
            .await
            .unwrap(),
        ItemEnd::Unknown,
        "nobody asked for it"
    );
    ask(&world, waiting).await;
    assert_eq!(
        store
            .item_change_done(waiting, done(), guests, moment(3))
            .await
            .unwrap(),
        ItemEnd::Over
    );
    let notices = store.item_notices().await.unwrap();
    assert_eq!(notices.len(), 1);
    assert_eq!(
        (notices[0].what.as_str(), notices[0].event, notices[0].at),
        ("mail", None, moment(3))
    );
    assert_eq!(notices[0].account, world.account);
    store.item_notice_seen(notices[0].id).await.unwrap();
    assert_eq!(store.item_notices().await.unwrap(), []);
}

#[tokio::test]
async fn an_outcome_of_another_kind_changes_nothing() {
    let mut world = World::new(Kind::Apart).await;
    world.create(0, "new", 10, None).await;
    let waiting = only(&world).await.id;
    ask(&world, waiting).await;
    let outcome = ItemOutcome::Move(MoveOutcome::Gone);
    assert!(
        world
            .store
            .item_change_done(waiting, outcome, None, moment(1))
            .await
            .is_err()
    );
    assert_eq!(only(&world).await.state, ItemState::Asked);
}

#[tokio::test]
async fn that_nobody_knows_whether_guests_were_told_is_kept_with_the_event() {
    let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, change(&name, "brunch")).await;
    let waiting = only(&world).await.id;
    ask(&world, waiting).await;
    let news = vec![EventNews::Event(Box::new(StoredEvent {
        event: EventRecord {
            description: None,
            ..record(&id(&name), "brunch", 10, EventKind::Single)
        },
        kept: Some(Kept::new("k".to_owned())),
        kept_with: None,
    }))];
    let saved = EventSaved {
        news,
        told: Told::Unknown,
        is_as_wished: true,
    };
    end(
        &world,
        waiting,
        ItemOutcome::Event(EventOutcome::Done(saved)),
    )
    .await;
    let open = world.store.open_event(event, None).await.unwrap().unwrap();
    assert!(open.told_unknown);
    // The answer said nothing of the description, so the event is asked for whole.
    assert!(open.has_to_be_read);
    assert_eq!(world.to_read().await, [event]);
}

/// The series is moved, and one occurrence of it was changed before the server has said so.
#[tokio::test]
async fn an_occurrence_keeps_its_change_when_its_series_moves() {
    for (is_moved_twice, state) in [(false, ItemState::Ready), (true, ItemState::Question)] {
        let (mut world, name) = one_event(Kind::Apart, "course", 10, Some((1, 4))).await;
        let event = shown(&world, "course").await.event;
        let at = |hour| EventWork::Change {
            seen: EventSeen {
                id: id(&name),
                occurrence: None,
            },
            wish: Box::new(EventWish {
                time: Some(time(hour)),
                ..EventWish::default()
            }),
            loses: Box::default(),
        };
        act(&mut world, 0, event, at(12)).await;
        let mut one = change(&name, "exam");
        if let EventWork::Change { seen, .. } = &mut one {
            seen.occurrence = Some(key(34));
        }
        act(&mut world, 0, event, one).await;
        if is_moved_twice {
            act(&mut world, 0, event, at(13)).await;
        }
        world.count().await;
        let there = shown(&world, "exam").await;
        assert_eq!(there.key, Some(key(34)));
        assert!(world.ask(0, Fate::Fine).await);
        let waiting = world.store.waiting_items().await.unwrap();
        let exam = waiting
            .iter()
            .find(|one| matches!(&one.call, ItemCall::Event(call) if call.work.seen().unwrap().occurrence.is_some()))
            .unwrap();
        assert_eq!(exam.state, state);
        let ItemCall::Event(call) = &exam.call else {
            panic!()
        };
        let named = call.work.seen().unwrap().occurrence;
        if is_moved_twice {
            assert_eq!(exam.problem.as_deref(), Some(WHICH_OCCURRENCE));
            assert_eq!(named, Some(key(34)));
        } else {
            assert_eq!(
                named,
                Some(key(36)),
                "it is planned for where the series is now"
            );
        }
    }
}

// Windows and the view.

#[tokio::test]
async fn where_we_count_one_window_grows_as_one_looks_further() {
    let (world, _) = one_event(Kind::Apart, "course", 10, Some((30, 12))).await;
    let calendar = world.calendars[0];
    assert_eq!(world.screen().await.len(), 3);
    let view = world.store.calendar_view(span(100, 200)).await.unwrap();
    assert_eq!(view.not_here, world.calendars);
    let windows = world
        .store
        .put_calendar_window(calendar, window(100, 200, false), moment(1))
        .await
        .unwrap();
    assert_eq!(windows.len(), 1);
    assert!(
        windows[0].cursor.is_some(),
        "it has everything, and is not read again"
    );
    // The series goes on in what the window has now, so it is counted again, and only for that.
    let to_count = world.store.events_to_count(10).await.unwrap();
    assert_eq!(to_count.len(), 1);
    let again = window(100, 200, false);
    world
        .store
        .put_calendar_window(calendar, again, moment(1))
        .await
        .unwrap();
    let mut world = world;
    world.count().await;
    let again = window(100, 200, false);
    world
        .store
        .put_calendar_window(calendar, again, moment(1))
        .await
        .unwrap();
    assert_eq!(world.store.events_to_count(10).await.unwrap(), []);
    let view = world.store.calendar_view(span(100, 200)).await.unwrap();
    assert_eq!(view.not_here, world.calendars[1..]);
    assert_eq!(view.rows.len(), 3);
    let nothing = world
        .store
        .put_calendar_window(calendar, window(5, 5, true), moment(1))
        .await
        .unwrap();
    assert_eq!(nothing, windows, "a span without length is none");
}

#[tokio::test]
async fn where_the_server_counts_a_few_windows_are_kept_beside_the_main_one() {
    let (world, _) = one_event(Kind::There, "lunch", 10, None).await;
    let calendar = world.calendars[0];
    let look = async |from: i64, at: i64| {
        let wish = window(from, from + 7, false);
        world
            .store
            .put_calendar_window(calendar, wish, moment(at))
            .await
            .unwrap()
    };
    assert_eq!(look(10, 1).await.len(), 1, "the main one has it");
    for (number, from) in [200, 300, 400].into_iter().enumerate() {
        let windows = look(from, 2 + i64::try_from(number).unwrap()).await;
        assert_eq!(windows.len(), number + 2);
        assert!(windows[0].is_main && windows[0].cursor.is_some());
        assert!(
            windows[1..]
                .iter()
                .all(|one| !one.is_main && one.cursor.is_none())
        );
    }
    // Looked at again it is the newest, so another one goes.
    look(200, 9).await;
    let windows = look(500, 10).await;
    let from: Vec<_> = windows[1..]
        .iter()
        .map(|one| one.from.unix_millis() / DAY)
        .collect();
    assert_eq!(from, [400, 200, 500]);
    assert_eq!(MAX_LOOKS, from.len());
}

/// Moved on, the main window is read again from the start, and what nobody keeps up to date any more goes; what waits stays.
#[tokio::test]
async fn where_the_server_counts_what_no_window_has_is_not_kept() {
    let mut world = World::new(Kind::There).await;
    let early = world.server.create(Item::new(0, "early", 10, None));
    world.server.create(Item::new(0, "earlier", 9, None));
    world.server.create(Item::new(0, "late", 30 * 24, None));
    world.sync().await;
    let event = shown(&world, "early").await.event;
    act(&mut world, 0, event, change(&early, "my words")).await;
    let moved = window(20, 60, true);
    let windows = world
        .store
        .put_calendar_window(world.calendars[0], moved, moment(1))
        .await
        .unwrap();
    assert_eq!(windows[0].cursor, None);
    assert!(
        windows[0].synced_at.is_some(),
        "what is there stays on the screen while it is read"
    );
    let titles: Vec<_> = world
        .screen()
        .await
        .into_iter()
        .map(|(_, title, _)| title)
        .collect();
    assert_eq!(titles, ["late", "my words"]);
}

#[tokio::test]
async fn a_reading_with_something_nobody_could_name_takes_nothing_away() {
    let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
    page(&mut world, 0, Vec::new(), 1).await;
    assert_eq!(world.screen().await.len(), 1);
    page(&mut world, 0, vec![EventNews::Unreadable(id(&name))], 0).await;
    assert_eq!(world.screen().await.len(), 1, "it is there, whatever it is");
    page(&mut world, 0, Vec::new(), 0).await;
    assert_eq!(world.screen().await, []);
}

#[tokio::test]
async fn since_when_the_server_stopped_keeping_an_event_up_to_date_is_kept() {
    let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
    let window = world
        .store
        .calendar_windows(world.calendars[0])
        .await
        .unwrap()[0]
        .id;
    let event = shown(&world, "lunch").await.event;
    for at in [50, 60] {
        let page = CalendarPage {
            news: Vec::new(),
            cursor: "d1".to_owned(),
            is_full: false,
            begins: false,
            unnamed: 0,
            has_more: false,
            stuck: vec![id(&name)],
        };
        assert!(
            world
                .store
                .apply_calendar_page(window, page, moment(at))
                .await
                .unwrap()
        );
        let open = world.store.open_event(event, None).await.unwrap().unwrap();
        assert_eq!(open.stuck_since, Some(moment(50)));
    }
    world
        .server
        .change(&name, |item| item.title = "brunch".to_owned());
    world.sync().await;
    assert_eq!(
        world
            .store
            .open_event(event, None)
            .await
            .unwrap()
            .unwrap()
            .stuck_since,
        None
    );
}

fn whole_days(first: i64, until: i64) -> EventTime {
    let day = |day| Day::from_epoch_days(day).unwrap();
    EventTime::AllDay {
        first: day(first),
        until: day(until),
    }
}

fn event(name: &str, change: impl FnOnce(&mut EventRecord)) -> EventNews {
    let draft = EventDraft {
        time: time(10),
        says: EventWish {
            title: Some(name.to_owned()),
            ..EventWish::default()
        },
    };
    let mut event = EventRecord::of_draft(id(&name.replace(' ', "-")), &draft, &[]);
    change(&mut event);
    EventNews::Event(Box::new(StoredEvent {
        event,
        kept: Some(Kept::new("k".to_owned())),
        kept_with: None,
    }))
}

#[tokio::test]
async fn a_view_has_everything_that_touches_it_whole_days_first() {
    let mut world = World::new(Kind::Apart).await;
    let news = vec![
        event("day", |event| event.time = whole_days(5, 6)),
        event("the day before", |event| event.time = whole_days(4, 5)),
        event("month", |event| event.time = whole_days(-9, 30)),
        event("no", |event| {
            event.time = whole_days(5, 6);
            event.answer = Some(Answer::Declined);
        }),
        event("early", |event| set(event, 5 * 24, 5 * 24 + 1)),
        event("at the start, without length", |event| {
            set(event, 5 * 24, 5 * 24);
        }),
        event("over at the start", |event| set(event, 5 * 24 - 1, 5 * 24)),
        event("since three days", |event| set(event, 2 * 24, 5 * 24 + 2)),
        event("at the end", |event| set(event, 6 * 24, 6 * 24 + 1)),
        event("two days", |event| event.time = whole_days(4, 6)),
        event("just two days", |event| set(event, 3 * 24 + 1, 5 * 24 + 1)),
    ];
    page(&mut world, 0, news, 0).await;
    world.count().await;
    let rows = world.store.calendar_view(span(5, 6)).await.unwrap().rows;
    let titles: Vec<_> = rows.iter().map(|row| row.title.as_str()).collect();
    let wanted = [
        "month",
        "two days",
        "day",
        "since three days",
        "just two days",
        "early",
        "at the start, without length",
    ];
    assert_eq!(titles, wanted);
    for most in [0, 1, 3, 4, 100] {
        world.check_month(-12, 50, most).await;
    }
    let hidden = CalendarLook {
        is_hidden: true,
        ..CalendarLook::default()
    };
    world
        .store
        .set_calendar_look(world.calendars[0], hidden)
        .await
        .unwrap();
    world.check_month(-12, 50, 3).await;
    let view = world.store.calendar_view(span(5, 6)).await.unwrap();
    assert!(view.rows.is_empty() && !view.not_here.contains(&world.calendars[0]));
}

fn set(event: &mut EventRecord, from: i64, until: i64) {
    let (EventTime::Timed { start, .. }, EventTime::Timed { start: end, .. }) =
        (time(from), time(until))
    else {
        unreachable!()
    };
    event.time = EventTime::Timed { start, end };
    event.moments = Some((moment(from), moment(until)));
}

/// The days of a month are as long as they are where the user is: when the clocks change one has 23 hours, another 25.
#[tokio::test]
async fn a_month_goes_by_when_its_days_begin() {
    let mut world = World::new(Kind::Apart).await;
    let news = vec![
        event("short day", |event| set(event, 23, 24)),
        event("both", |event| set(event, 22, 25)),
        event("next", |event| set(event, 24, 25)),
        event("after", |event| set(event, 48, 49)),
        event("whole", |event| event.time = whole_days(1, 3)),
    ];
    page(&mut world, 0, news, 0).await;
    let span = |begins: &[i64], until| MonthSpan {
        first: Day::from_epoch_days(0).unwrap(),
        begins: begins.iter().map(|hour| moment(*hour)).collect(),
        until: moment(until),
        most: 9,
    };
    let month = world
        .store
        .calendar_month(span(&[0, 23, 48], 72))
        .await
        .unwrap();
    let titles = |day: &MonthDay| -> Vec<String> {
        assert_eq!(day.all, day.shown.len());
        let title = |at: &usize| month.rows[*at].title.as_str().to_owned();
        day.shown.iter().map(title).collect()
    };
    let days: Vec<_> = month.days.iter().map(titles).collect();
    assert_eq!(days[0], ["both"]);
    assert_eq!(days[1], ["whole", "both", "short day", "next"]);
    assert_eq!(days[2], ["whole", "after"]);
    assert_eq!(month.rows.len(), 5);
    let none = world.store.calendar_month(span(&[], 0)).await.unwrap();
    assert!(none.rows.is_empty() && none.days.is_empty());
}

/// Whoever looks at the calendar does not wait for what is being written, and sees all of it when that is done.
#[tokio::test(flavor = "multi_thread")]
async fn a_view_does_not_wait_for_what_is_written() {
    let (mut world, name) = one_event(Kind::Files, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let (began, begins) = tokio::sync::oneshot::channel();
    let store = world.store.clone();
    let writing = tokio::spawn(async move {
        let step = store.step(move |db| {
            db.run("UPDATE events SET title = 'half'", [])?;
            began.send(()).unwrap();
            wait.recv().unwrap();
            db.run("UPDATE events SET title = 'whole'", [])
        });
        step.await.unwrap()
    });
    begins.await.unwrap();
    assert_eq!(shown(&world, "lunch").await.event, event);
    world.check_month(0, 3, 2).await;
    assert!(world.store.open_event(event, None).await.unwrap().is_some());
    assert_eq!(world.store.calendars().await.unwrap().len(), 3);
    let contents = world.store.calendar_contents(world.calendars[0], moment(0));
    assert_eq!(
        contents.await.unwrap().next.unwrap().title.as_str(),
        "lunch"
    );
    go.send(()).unwrap();
    writing.await.unwrap();
    shown(&world, "whole").await;
    act(&mut world, 0, event, change(&name, "brunch")).await;
    shown(&world, "brunch").await;
}

/// What a view draws is of the event, whichever of it changes.
#[tokio::test]
async fn whatever_changes_of_an_event_is_drawn() {
    let (world, _) = one_event(Kind::Files, "lunch", 10, None).await;
    let other = world.calendars[1].raw();
    let differ = world.store.step(move |db| {
        let mut differ = Vec::new();
        for (column, value) in [
            ("title", "'supper'".to_owned()),
            ("place", "'home'".to_owned()),
            ("show_as", "2".to_owned()),
            ("privacy", "1".to_owned()),
            ("answer", "1".to_owned()),
            ("answer", "NULL".to_owned()),
            ("reminder", "15".to_owned()),
            ("signs", "3".to_owned()),
            ("waits", "1".to_owned()),
            ("shown_in", other.to_string()),
            ("calendar_id", other.to_string()),
            ("shown_in", "NULL".to_owned()),
        ] {
            db.run(&format!("UPDATE events SET {column} = {value}"), [])?;
            let drawn = match column {
                "shown_in" | "calendar_id" => ("calendar_id", "coalesce(e.shown_in, e.calendar_id)".to_owned()),
                same => (same, format!("e.{same}")),
            };
            if db.exists(
                &format!(
                    "SELECT 1 FROM occurrences AS o JOIN events AS e ON e.id = o.event_id WHERE o.{} IS NOT {}",
                    drawn.0, drawn.1
                ),
                [],
            )? {
                differ.push(column);
            }
        }
        Ok(differ)
    });
    assert_eq!(differ.await.unwrap(), [""; 0]);
}

/// Events of one day come from all over the file: a view reads them as they lie in the order of time, and a month says how many
/// there are from an index alone.
#[tokio::test]
async fn no_view_looks_up_event_by_event() {
    let world = World::new(Kind::Files).await;
    let plans = world.store.step(|db| {
        let plan = |sql: &str, count: usize| {
            let values = vec![0_i64; count];
            db.all(
                &format!("EXPLAIN QUERY PLAN {sql}"),
                rusqlite::params_from_iter(values),
                |row| row.get::<_, String>(3),
            )
        };
        let mut plans = Vec::new();
        for sql in view::statements().iter().chain(&view::month_statements()) {
            plans.push(plan(sql, 4)?.join(" / "));
        }
        for sql in view::row_statements() {
            plans.push(plan(&sql, 6)?.join(" / "));
        }
        for sql in view::afar_statements() {
            plans.push(plan(&sql, 4)?.join(" / "));
        }
        Ok(plans)
    });
    let plans = plans.await.unwrap();
    assert_eq!(
        plans,
        [
            "SEARCH o USING COVERING INDEX occurrences_drawn (all_day=? AND starts>? AND starts<?)",
            "SEARCH o USING INDEX occurrences_long (all_day=? AND ends>?)",
            "SEARCH o USING COVERING INDEX occurrences_in_days (all_day=? AND starts>? AND starts<?)",
            "SEARCH o USING COVERING INDEX occurrences_long (all_day=? AND ends>?)",
            "SEARCH o USING COVERING INDEX occurrences_drawn (all_day=? AND starts=? AND ends=? AND calendar_id=? AND event_id=? AND key=?)",
            "SEARCH o USING PRIMARY KEY (event_id=? AND key=?)",
            "SEARCH o USING COVERING INDEX occurrences_drawn (all_day=? AND starts>?)",
            "SEARCH o USING INDEX occurrences_long (all_day=? AND ends>?)",
        ]
    );
}

// Counting.

#[tokio::test]
async fn what_was_counted_of_an_older_version_is_refused() {
    let mut world = World::new(Kind::Apart).await;
    let name = world
        .server
        .create(Item::new(0, "course", 10, Some((1, 4))));
    world.sync().await;
    let old = world.store.events_to_count(9).await.unwrap().remove(0);
    world.server.change(&name, |item| item.start = 12);
    world.sync().await;
    let nothing = Counted {
        rows: Vec::new(),
        is_cut_off: false,
        is_unknown: false,
    };
    let store = &world.store;
    assert!(
        !store
            .put_occurrences(old.event, old.revision, nothing.clone())
            .await
            .unwrap()
    );
    let new = store.events_to_count(9).await.unwrap().remove(0);
    let cut_off = Counted {
        is_cut_off: true,
        rows: vec![OccurrenceRow {
            key: key(12),
            time: OccurrenceTime::Timed(moment(12), moment(13)),
            said_by: None,
        }],
        ..nothing
    };
    assert!(
        store
            .put_occurrences(new.event, new.revision, cut_off)
            .await
            .unwrap()
    );
    assert!(store.calendar_view(span(0, 9)).await.unwrap().is_cut_off);
}

/// Another word in it changes no time, and another zone every one.
#[tokio::test]
async fn a_series_is_counted_again_only_when_its_times_can_be_others() {
    let (mut world, name) = one_event(Kind::Files, "course", 10, Some((1, 4))).await;
    assert_eq!(world.store.events_to_count(9).await.unwrap(), []);
    let event = shown(&world, "course").await.event;
    act(&mut world, 0, event, change(&name, "lesson")).await;
    assert_eq!(world.store.events_to_count(9).await.unwrap(), []);
    let berlin = WindowWish {
        zone: "Europe/Berlin".to_owned(),
        ..window(-10, DAYS + 40, true)
    };
    let calendar = world.calendars[0];
    world
        .store
        .put_calendar_window(calendar, berlin, moment(1))
        .await
        .unwrap();
    let to_count = world.store.events_to_count(9).await.unwrap();
    assert_eq!(
        (to_count.len(), to_count[0].zone.as_str()),
        (1, "Europe/Berlin")
    );
}

// Search, drafts, reminders.

async fn index(world: &World) {
    while world.store.index_waiting().await.unwrap() {}
}

/// These words, wherever they are, at this hour.
pub(super) fn looks_for(words: &str, now: i64) -> EventSearch {
    EventSearch {
        text: words.to_owned(),
        calendar: None,
        span: span(-400, 400),
        now: moment(now),
        today: Day::from_epoch_days(now.div_euclid(24)).unwrap(),
        most: 10,
    }
}

fn titles(events: &[ViewRow]) -> Vec<&str> {
    events.iter().map(|one| one.title.as_str()).collect()
}

async fn found(world: &World, words: &str, now: i64) -> (Vec<String>, Vec<String>) {
    let found = world.store.search_events(looks_for(words, now)).await;
    let found = found.unwrap();
    assert!(!found.is_cut_off);
    let titles = |events: Vec<ViewRow>| {
        events
            .into_iter()
            .map(|one| one.title.as_str().to_owned())
            .collect()
    };
    (titles(found.coming), titles(found.earlier))
}

/// Meetings with somebody are found by the whole address, by whoever invites as well as who is invited.
#[tokio::test]
async fn meetings_with_somebody_are_told_from_those_with_others() {
    let mut world = World::new(Kind::Apart).await;
    let mut news = Vec::new();
    for (number, who) in ["Ada", "Ada", "Hada", "Ada", "Bob"].iter().enumerate() {
        let hour = 10 + i64::try_from(number).unwrap() * 10;
        let name = format!("m{number}");
        let mut event = record(&id(&name), &name, hour, EventKind::Single);
        let who = crate::testing::person(who);
        if number == 3 {
            event.organizer = Some(who);
        } else {
            event.people = record_people();
            event.people[0].who = who;
        }
        news.push(EventNews::Event(Box::new(StoredEvent {
            event,
            kept: None,
            kept_with: None,
        })));
    }
    page(&mut world, 1, news, 0).await;
    index(&world).await;
    let store = &world.store;
    let ada = || vec!["ADA@example.com".to_owned()];
    let title = |event: &FoundEvent| event.title.as_str().to_owned();
    let lately = store.lately_with(ada(), moment(25), 9).await.unwrap();
    assert_eq!(lately.next.as_ref().map(title), Some("m3".to_owned()));
    let earlier: Vec<_> = lately.meetings.iter().map(title).collect();
    assert_eq!(earlier, ["m1", "m0"]);
    let lately = store.lately_with(ada(), moment(0), 1).await.unwrap();
    assert_eq!(lately.next.as_ref().map(title), Some("m0".to_owned()));
    assert_eq!(lately.meetings, []);
}

#[tokio::test]
async fn events_are_found_by_all_their_words_with_what_waits() {
    let (mut world, name) = one_event(Kind::Files, "Čaj s Adou", 10, None).await;
    let series = world
        .server
        .create(Item::new(0, "Course", 20, Some((1, 5))));
    world.sync().await;
    world.count().await;
    index(&world).await;
    let none = Vec::<String>::new();
    assert_eq!(
        found(&world, "caj ado", 0).await,
        (vec!["Čaj s Adou".to_owned()], none.clone())
    );
    assert_eq!(
        found(&world, "caj nobody", 0).await,
        (none.clone(), none.clone())
    );
    assert_eq!(found(&world, "  ", 0).await, (none.clone(), none.clone()));
    // The description says "about" and the title.
    assert_eq!(
        found(&world, "about course", 50).await,
        (vec!["Course".to_owned()], vec!["Course".to_owned()])
    );
    let event = shown(&world, "Čaj s Adou").await.event;
    act(&mut world, 0, event, change(&name, "Káva")).await;
    assert_eq!(found(&world, "kava", 0).await.0.len(), 1, "at once");
    index(&world).await;
    assert_eq!(
        found(&world, "KAVA", 100).await,
        (none.clone(), vec!["Káva".to_owned()])
    );
    world.server.delete(&series);
    world.sync().await;
    index(&world).await;
    assert_eq!(found(&world, "course", 0).await, (none.clone(), none));
    let left: u32 = world
        .store
        .call(|connection, path| {
            crate::db::Db::new(connection, path).count("SELECT count(*) FROM event_index", [])
        })
        .await
        .unwrap();
    assert_eq!(left, 1, "words of events that are gone");
}

/// A series is one row in each part: the next of it, and the last one that is over. Whole days are over when their day is.
#[tokio::test]
async fn a_search_goes_by_days_calendar_and_place_in_the_row() {
    let mut world = World::new(Kind::Files).await;
    let whole = event("holiday", |event| {
        event.title = my_mail_model::Subject::new("planning day");
        event.time = whole_days(2, 3);
    });
    let timed = |name: &str, hour: i64| {
        EventNews::Event(Box::new(StoredEvent {
            event: record(
                &id(name),
                &format!("planning {name}"),
                hour,
                EventKind::Single,
            ),
            kept: None,
            kept_with: None,
        }))
    };
    page(
        &mut world,
        0,
        vec![whole, timed("early", 10), timed("late", 100)],
        0,
    )
    .await;
    page(&mut world, 1, vec![timed("there", 60)], 0).await;
    index(&world).await;
    let find = |search| {
        let store = world.store.clone();
        async move { store.search_events(search).await.unwrap() }
    };
    let all = find(looks_for("planning", 36)).await;
    assert_eq!(titles(&all.earlier), ["planning early"]);
    let coming = ["planning day", "planning there", "planning late"];
    assert_eq!(titles(&all.coming), coming);
    // On its evening the whole day still goes on.
    let all = find(looks_for("planning", 71)).await;
    assert_eq!(titles(&all.coming), ["planning day", "planning late"]);
    let all = find(looks_for("planning", 73)).await;
    assert_eq!(titles(&all.coming), ["planning late"]);
    assert_eq!(
        titles(&all.earlier),
        ["planning there", "planning day", "planning early"]
    );

    // What only touches the days counts.
    let within = |first, until| EventSearch {
        span: span(first, until),
        ..looks_for("planning", 0)
    };
    assert_eq!(titles(&find(within(0, 1)).await.coming), ["planning early"]);
    assert_eq!(
        titles(&find(within(2, 3)).await.coming),
        ["planning day", "planning there"]
    );
    assert_eq!(find(within(5, 9)).await, EventsFound::default());

    let calendars = world.store.calendars().await.unwrap();
    let there = all.earlier[0].calendar;
    let only = EventSearch {
        calendar: Some(there),
        ..looks_for("planning", 0)
    };
    assert_eq!(titles(&find(only.clone()).await.coming), ["planning there"]);
    assert!(calendars.iter().any(|one| one.id == there));
    assert!(world.store.show_calendar(there, false).await.unwrap());
    assert_eq!(find(only).await, EventsFound::default(), "it is hidden");

    let two = EventSearch {
        most: 2,
        ..looks_for("planning", 0)
    };
    let some = find(two.clone()).await;
    assert!(some.is_cut_off);
    assert_eq!(titles(&some.coming), ["planning early", "planning day"]);
    let three = EventSearch { most: 3, ..two };
    assert!(!find(three.clone()).await.is_cut_off);
    assert!(!format!("{three:?}").contains("planning"));
}

#[tokio::test]
async fn when_the_user_works_is_kept_by_account() {
    use my_mail_model::{Weekday, Weekdays, WorkTimes};
    let world = World::new(Kind::Apart).await;
    let store = &world.store;
    let account = store.calendars().await.unwrap()[0].account;
    assert_eq!(store.work_times().await.unwrap(), []);
    let days: Weekdays = [Weekday::Monday, Weekday::Sunday].into_iter().collect();
    let times = WorkTimes::new(days, 480, 1_440, Some("Europe/Berlin".to_owned())).unwrap();
    store
        .keep_work_times(account, Some(times.clone()))
        .await
        .unwrap();
    assert_eq!(
        store.work_times().await.unwrap(),
        [(account, times.clone())]
    );
    let shorter = WorkTimes {
        until: 960,
        zone: None,
        ..times
    };
    store
        .keep_work_times(account, Some(shorter.clone()))
        .await
        .unwrap();
    assert_eq!(
        store.work_times().await.unwrap(),
        [(account, shorter.clone())]
    );
    store.set_removal_pending(account, true).await.unwrap();
    assert_eq!(store.work_times().await.unwrap(), []);
    store.set_removal_pending(account, false).await.unwrap();
    store.keep_work_times(account, None).await.unwrap();
    assert_eq!(store.work_times().await.unwrap(), []);
    // One that has gone meanwhile is no error.
    let gone = my_mail_model::AccountId::random();
    store.keep_work_times(gone, Some(shorter)).await.unwrap();
    assert_eq!(store.work_times().await.unwrap(), []);
}

#[tokio::test]
async fn an_event_being_written_and_put_off_reminders_outlive_a_restart() {
    let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    let draft = EventDraftRow {
        id: None,
        account: world.account,
        calendar: Some(world.calendars[1]),
        event: Some(event),
        is_change: true,
        fields: "{}".to_owned(),
        time: my_mail_model::OccurrenceTime::Timed(moment(1), moment(2)),
        files: Vec::new(),
        changed_at: moment(3),
    };
    let number = world.store.keep_event_draft(draft.clone()).await.unwrap();
    let draft = EventDraftRow {
        id: Some(number),
        fields: "{\"title\":1}".to_owned(),
        ..draft
    };
    assert_eq!(
        world.store.keep_event_draft(draft.clone()).await.unwrap(),
        number
    );
    let mark = ReminderMark {
        event,
        key: None,
        minutes: 30,
        snoozed_until: Some(moment(8)),
    };
    let time = my_mail_model::OccurrenceTime::Timed(moment(10), moment(11));
    world.store.mark_reminder(mark, time).await.unwrap();
    world.restart().await;
    assert_eq!(
        world.store.event_drafts().await.unwrap(),
        std::slice::from_ref(&draft)
    );
    assert_eq!(world.store.reminder_marks().await.unwrap(), [mark]);
    // The event goes, and what the user is writing about it stays.
    world.server.delete(&name);
    world.sync().await;
    let left = EventDraftRow {
        event: None,
        ..draft
    };
    assert_eq!(world.store.event_drafts().await.unwrap(), [left]);
    assert_eq!(world.store.reminder_marks().await.unwrap(), []);
    world.store.drop_event_draft(number).await.unwrap();
    assert_eq!(world.store.event_drafts().await.unwrap(), []);
}

/// Who hides a calendar tidies the view, and still wants to be reminded.
#[tokio::test]
async fn what_is_ahead_has_hidden_calendars_and_says_what_events_are_called() {
    let mut world = World::new(Kind::Apart).await;
    let one = Item::new(0, "lunch", 10, None);
    let name = world.server.create(one);
    let series = world
        .server
        .create(Item::new(0, "course", 14, Some((1, 3))));
    let hidden = world.server.create(Item::new(1, "walk", 12, None));
    world.sync().await;
    world.count().await;
    let look = CalendarLook {
        is_hidden: true,
        ..CalendarLook::default()
    };
    let other = world.calendars[1];
    world.store.set_calendar_look(other, look).await.unwrap();

    assert!(world.view().await.iter().all(|row| row.calendar != other));
    let ahead = world.store.events_ahead(span(0, 100)).await.unwrap();
    let titles: Vec<_> = ahead
        .view
        .rows
        .iter()
        .map(|row| row.title.as_str())
        .collect();
    assert_eq!(titles, ["lunch", "walk", "course", "course", "course"]);
    let called = |title: &str| {
        let row = ahead
            .view
            .rows
            .iter()
            .find(|row| row.title.as_str() == title);
        ahead.names[&row.unwrap().event].clone()
    };
    assert_eq!(called("lunch").remote, Some(id(&name)));
    assert_eq!(called("walk").remote, Some(id(&hidden)));
    assert_ne!(called("lunch"), called("walk"));
    // Its occurrences have ids of their own, which only the server knows: they are looked for with this one.
    let course = called("course");
    assert_eq!((course.remote, course.is_series), (Some(id(&series)), true));
    assert!(course.calendar.is_some() && course.calendar == called("lunch").calendar);
    assert!(!called("lunch").is_series);
    assert!(!format!("{:?}", called("lunch")).contains(&name));

    // One that is being made has no id there yet.
    world.create(0, "new", 30, None).await;
    let ahead = world.store.events_ahead(span(0, 100)).await.unwrap();
    let new = ahead
        .view
        .rows
        .iter()
        .find(|row| row.title.as_str() == "new");
    assert_eq!(ahead.names[&new.unwrap().event].remote, None);
}

// Accounts.

/// Until the main calendar was read through, the agenda of before is shown; from then on nothing brings it back.
#[tokio::test]
async fn the_agenda_of_before_stays_until_the_main_calendar_was_read() {
    let mut world = World::new(Kind::Apart).await;
    let agenda = |world: &World| crate::KeptAgenda {
        account: world.account,
        from: moment(0),
        until: moment(24),
        read_at: moment(0),
        entries: Vec::new(),
    };
    world.store.keep_agenda(agenda(&world)).await.unwrap();
    for number in 0..3 {
        world.server.create(Item::new(0, "x", number, None));
    }
    while world.page(1, 0, 7).await {}
    assert!(world.page(0, 0, 2).await, "more is to come");
    let from_agenda = async |world: &World| {
        world
            .store
            .calendar_view(span(0, 1))
            .await
            .unwrap()
            .from_agenda
    };
    assert_eq!(from_agenda(&world).await, [world.account]);
    while world.page(0, 0, 7).await {}
    assert_eq!(from_agenda(&world).await, []);
    world.store.keep_agenda(agenda(&world)).await.unwrap();
    assert_eq!(world.store.agendas().await.unwrap(), []);
}

/// The account an event is on its way to is removed: the event is where it was, and nothing waits for it.
#[tokio::test]
async fn a_move_into_an_account_that_is_removed_is_let_go() {
    let (mut world, name) = one_event(Kind::Files, "lunch", 10, None).await;
    let (account, calendar) = (world.far, world.calendars[2]);
    let event = shown(&world, "lunch").await.event;
    let ItemCall::Move(call) = to_other(&mut world, &name) else {
        panic!()
    };
    let call = ItemCall::Move(MoveCall {
        account: Some(account),
        to: id("far"),
        ..call
    });
    world.add(call, Some(event), None).await;
    assert_eq!(shown(&world, "lunch").await.calendar, calendar);
    let losses = world.store.not_on_server(account).await.unwrap();
    assert_eq!(losses.changes, 1, "it would be lost there too");
    world.remove_far().await;
    assert_eq!(world.screen().await, [(0, "lunch".to_owned(), 10)]);
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
}

#[tokio::test]
async fn an_id_that_names_nothing_is_no_error() {
    let mut world = World::new(Kind::Apart).await;
    world.create(0, "new", 10, None).await;
    let waiting = only(&world).await;
    let event = waiting.event.unwrap();
    assert!(
        !world.store.let_item_change_go(waiting.id).await.unwrap(),
        "it is on its way"
    );
    world
        .store
        .item_change_failed(waiting.id, "no".to_owned())
        .await
        .unwrap();
    assert!(world.store.let_item_change_go(waiting.id).await.unwrap());
    let store = &world.store;
    assert_eq!(store.open_event(event, None).await.unwrap(), None);
    assert!(store.let_item_change_go(waiting.id).await.unwrap());
    assert_eq!(
        store.ask_item_change(waiting.id, moment(1)).await.unwrap(),
        None
    );
    store.retry_item_change(waiting.id).await.unwrap();
    store
        .item_change_failed(waiting.id, "x".to_owned())
        .await
        .unwrap();
    store
        .plan_item_change(waiting.id, Kept::new("x".to_owned()))
        .await
        .unwrap();
    assert!(
        !store
            .replace_item_change(waiting.id, waiting.call, None)
            .await
            .unwrap()
    );
    let gone: RemoteId = id("nobody");
    let call = world.event_call(0, delete(gone.as_str()));
    assert_eq!(world.add(call, None, None).await, ItemsAdded::Gone);
}

// What the owner of the crate asked for.

/// Only answers about the change itself can end it. A server that is away for a month ends nothing.
#[tokio::test]
async fn a_change_is_given_up_only_after_answers_about_it() {
    let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, change(&name, "brunch")).await;
    let waiting = only(&world).await.id;
    let again = async |is_about_it| {
        ask(&world, waiting).await;
        let store = &world.store;
        let why = Some("no".to_owned());
        store
            .item_change_again(waiting, moment(0), why, is_about_it)
            .await
            .unwrap()
    };
    for _ in 0..40 {
        assert_eq!(again(false).await, Some(ItemState::Ready));
    }
    for _ in 1..MOST_TRIES {
        assert_eq!(again(true).await, Some(ItemState::Ready));
    }
    assert_eq!(again(true).await, Some(ItemState::Failed));
    assert_eq!(only(&world).await.problem.as_deref(), Some("no"));
    let not_asked = world
        .store
        .item_change_again(waiting, moment(0), None, true);
    assert_eq!(not_asked.await.unwrap(), None);
    // Tried again by the user it has all its tries again.
    world.store.retry_item_change(waiting).await.unwrap();
    ask(&world, waiting).await;
    let once_more = world
        .store
        .item_change_again(waiting, moment(0), None, true);
    assert_eq!(once_more.await.unwrap(), Some(ItemState::Ready));
}

/// What was done after a change that failed was done on top of it: one thing to decide, then the rest goes on.
#[tokio::test]
async fn a_failed_change_holds_up_what_was_done_on_top_of_it() {
    let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
    world.server.create(Item::new(0, "tea", 15, None));
    world.sync().await;
    let event = shown(&world, "lunch").await.event;
    let other = shown(&world, "tea").await.event;
    act(&mut world, 0, event, change(&name, "brunch")).await;
    let first = only(&world).await.id;
    world
        .store
        .item_change_failed(first, "no".to_owned())
        .await
        .unwrap();
    act(&mut world, 0, event, change(&name, "dinner")).await;
    assert_eq!(world.store.items_to_ask(moment(9)).await.unwrap(), []);
    let tea = world
        .store
        .open_event(other, None)
        .await
        .unwrap()
        .unwrap()
        .event
        .id;
    act(&mut world, 0, other, change(tea.as_str(), "coffee")).await;
    let due = world.store.items_to_ask(moment(9)).await.unwrap();
    assert_eq!(due.len(), 1, "other events go on");
    assert!(world.store.let_item_change_go(first).await.unwrap());
    assert_eq!(world.store.items_to_ask(moment(9)).await.unwrap().len(), 2);
}

/// Deleting the event settles everything that was still to decide about it.
#[tokio::test]
async fn an_event_can_be_deleted_whatever_failed_about_it() {
    for is_question in [false, true] {
        let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
        let event = shown(&world, "lunch").await.event;
        act(&mut world, 0, event, change(&name, "brunch")).await;
        let first = only(&world).await.id;
        let why = "why".to_owned();
        if is_question {
            world.store.item_change_question(first, why).await.unwrap();
        } else {
            world.store.item_change_failed(first, why).await.unwrap();
        }
        act(&mut world, 0, event, delete(&name)).await;
        assert!(world.ask(0, Fate::Fine).await);
        assert_eq!(world.store.waiting_items().await.unwrap(), []);
        assert_eq!(world.screen().await, []);
    }
}

#[tokio::test]
async fn how_many_changes_go_with_one_that_is_let_go_is_said() {
    let mut world = World::new(Kind::Apart).await;
    world.create(0, "new", 10, None).await;
    world.count().await;
    let row = shown(&world, "new").await;
    let new = world
        .store
        .open_event(row.event, None)
        .await
        .unwrap()
        .unwrap()
        .event
        .id;
    for title in ["newer", "newest"] {
        act(&mut world, 0, row.event, change(new.as_str(), title)).await;
    }
    let waiting = world.store.waiting_items().await.unwrap();
    let needed: Vec<_> = waiting.iter().map(|one| one.needed_by.clone()).collect();
    assert_eq!(
        needed,
        [vec![waiting[1].id, waiting[2].id], Vec::new(), Vec::new()],
        "a change of an event is not lost with another change of it"
    );
}

/// The user agreed to those they were told of. What came since needs a yes of its own.
#[tokio::test]
async fn no_more_goes_with_a_change_than_the_user_was_told_of() {
    let mut world = World::new(Kind::Apart).await;
    world.create(0, "new", 10, None).await;
    world.count().await;
    let row = shown(&world, "new").await;
    let open = world.store.open_event(row.event, None).await.unwrap();
    let new = open.unwrap().event.id;
    act(&mut world, 0, row.event, change(new.as_str(), "newer")).await;
    let told = world.store.waiting_items().await.unwrap();
    let first = told[0].id;
    let let_go = |others| world.store.let_item_change_go_with(first, others);
    assert_eq!(
        let_go(told[0].needed_by.clone()).await.unwrap(),
        LetGone::OnItsWay
    );
    world
        .store
        .item_change_failed(first, "why".to_owned())
        .await
        .unwrap();
    act(&mut world, 0, row.event, change(new.as_str(), "newest")).await;

    let let_go = |others| world.store.let_item_change_go_with(first, others);
    let before = world.store.waiting_items().await.unwrap();
    assert_eq!(before.len(), 3);
    for others in [Vec::new(), told[0].needed_by.clone()] {
        assert_eq!(let_go(others).await.unwrap(), LetGone::MoreGoes);
        assert_eq!(world.store.waiting_items().await.unwrap(), before);
    }
    let all = before[0].needed_by.clone();
    assert_eq!(all.len(), 2);
    assert_eq!(let_go(all).await.unwrap(), LetGone::Gone);
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
    assert_eq!(world.screen().await, []);
    // One that is over takes nothing with it.
    assert_eq!(let_go(Vec::new()).await.unwrap(), LetGone::Gone);
}

/// Of those the user agreed to one is over by now: nothing stands in the way.
#[tokio::test]
async fn fewer_may_go_with_a_change_than_the_user_was_told_of() {
    let mut world = World::new(Kind::Apart).await;
    world.create(0, "new", 10, None).await;
    world.count().await;
    let row = shown(&world, "new").await;
    let open = world.store.open_event(row.event, None).await.unwrap();
    let new = open.unwrap().event.id;
    act(&mut world, 0, row.event, change(new.as_str(), "newer")).await;
    let told = world.store.waiting_items().await.unwrap();
    let (first, others) = (told[0].id, told[0].needed_by.clone());
    for id in [told[0].id, told[1].id] {
        world
            .store
            .item_change_failed(id, "why".to_owned())
            .await
            .unwrap();
    }
    assert!(world.store.let_item_change_go(told[1].id).await.unwrap());
    let gone = world.store.let_item_change_go_with(first, others).await;
    assert_eq!(gone.unwrap(), LetGone::Gone);
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
}

/// Answers of the agenda of before and those from here never overtake each other.
#[tokio::test]
async fn an_answer_takes_the_place_of_one_from_the_agenda_of_before() {
    let (mut world, name) = one_event(Kind::There, "invitation", 10, None).await;
    let event = shown(&world, "invitation").await.event;
    let old = |event: &str, asked_at| crate::PendingAnswer {
        account: world.account,
        event: event.parse().unwrap(),
        message: my_mail_model::MessageId::from_raw(1).unwrap(),
        answer: crate::InvitationAnswer::Accepted,
        before: None,
        propose: None,
        comment: String::new(),
        due_at: moment(1),
        asked_at,
    };
    world.store.put_answer(old(&name, None)).await.unwrap();
    world.store.put_answer(old("another", None)).await.unwrap();
    let asked = old(&name, Some(moment(2)));
    let answer = |answer| EventWork::Answer {
        seen: EventSeen {
            id: id(&name),
            occurrence: None,
        },
        reply: my_mail_model::Reply::new(answer),
    };
    // As long as Undo can take the new one back the old one is still there: the user had said that.
    let work = answer(Answer::Declined);
    let call = world.event_call(0, work);
    let added = world.add(call.clone(), Some(event), Some(moment(5))).await;
    let ItemsAdded::Step(step) = added else {
        panic!("{added:?}")
    };
    assert_eq!(world.store.pending_answers().await.unwrap().len(), 2);
    assert!(world.store.undo_item_step(step).await.unwrap());
    assert_eq!(world.store.pending_answers().await.unwrap().len(), 2);
    world.add(call, Some(event), Some(moment(5))).await;
    let waiting = only(&world).await.id;
    let first = world.store.ask_item_change(waiting, moment(5)).await;
    assert!(first.unwrap().is_some());
    let left = world.store.pending_answers().await.unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].event.as_str(), "another");
    let again = world
        .store
        .item_change_again(waiting, moment(5), None, false);
    assert_eq!(again.await.unwrap(), Some(ItemState::Ready));
    world.store.put_answer(asked).await.unwrap();
    assert_eq!(world.store.items_to_ask(moment(9)).await.unwrap(), []);
    // One more answer does not make it forgotten that the first may be on its way.
    act(&mut world, 0, event, answer(Answer::Tentative)).await;
    assert_eq!(world.store.pending_answers().await.unwrap().len(), 2);
    assert_eq!(world.store.items_to_ask(moment(9)).await.unwrap(), []);
    world
        .store
        .drop_answer(world.account, name.parse().unwrap())
        .await
        .unwrap();
    assert_eq!(world.store.items_to_ask(moment(9)).await.unwrap().len(), 1);
}

/// In its second stage a move has begun, though nothing was asked for that stage yet: nobody rewrites or drops it.
#[tokio::test]
async fn a_move_that_has_begun_is_not_given_up_when_a_calendar_vanishes() {
    let (mut world, name) = one_event(Kind::Files, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    let call = to_other(&mut world, &name);
    world.add(call, Some(event), None).await;
    let waiting = only(&world).await.id;
    ask(&world, waiting).await;
    let next = MoveOutcome::GoesOn(Kept::new("second".to_owned()));
    end(&world, waiting, ItemOutcome::Move(next)).await;
    world
        .store
        .calendar_is_gone(world.calendars[1], moment(2))
        .await
        .unwrap();
    assert_eq!(only(&world).await.state, ItemState::Ready);
    assert_eq!(ask(&world, waiting).await.kept.unwrap().as_str(), "second");
}

#[tokio::test]
async fn an_event_whose_move_was_cut_off_by_a_removal_is_read_anew() {
    for has_begun in [false, true] {
        let (mut world, name) = one_event(Kind::Files, "lunch", 10, None).await;
        let event = shown(&world, "lunch").await.event;
        let ItemCall::Move(call) = to_other(&mut world, &name) else {
            panic!()
        };
        let call = MoveCall {
            account: Some(world.far),
            to: id("far"),
            ..call
        };
        world.add(ItemCall::Move(call), Some(event), None).await;
        if has_begun {
            ask(&world, only(&world).await.id).await;
        }
        world.remove_far().await;
        assert_eq!(world.to_read().await.len(), usize::from(has_begun));
    }
}

/// More events than are deleted at once.
#[tokio::test]
async fn an_account_with_many_events_is_removed_whole() {
    let mut world = World::new(Kind::Files).await;
    for number in 0..1_100 {
        world.server.create(Item::new(2, "far", number % 700, None));
    }
    world.server.create(Item::new(0, "near", 5, None));
    world.sync().await;
    world.create(2, "waits", 7, None).await;
    world.remove_far().await;
    assert_eq!(world.screen().await, [(0, "near".to_owned(), 5)]);
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
    let left = world.store.call(|connection, path| {
        crate::db::Db::new(connection, path).count("SELECT count(*) FROM events", [])
    });
    assert_eq!(left.await.unwrap(), 1);
}

/// A statement that would forget a waiting change is an error, and no loss.
#[tokio::test]
async fn what_a_waiting_change_is_about_cannot_be_deleted() {
    let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, change(&name, "brunch")).await;
    for sql in ["DELETE FROM events", "DELETE FROM calendars"] {
        assert!(
            world.store.step(move |db| db.run(sql, [])).await.is_err(),
            "{sql}"
        );
    }
    assert_eq!(world.screen().await.len(), 1);
}

#[tokio::test]
async fn events_that_are_missing_in_the_index_are_put_back_in_line() {
    let (world, _) = one_event(Kind::Apart, "lunch", 10, None).await;
    assert_eq!(world.store.events_to_be_indexed().await.unwrap(), 1);
    index(&world).await;
    assert_eq!(world.store.events_to_be_indexed().await.unwrap(), 0);
    assert_eq!(world.store.index_missing().await.unwrap(), 0);
    let lost = world
        .store
        .step(|db| db.run("DELETE FROM event_index WHERE rowid > 0", []));
    lost.await.unwrap();
    assert_eq!(found(&world, "lunch", 0).await.0.len(), 0);
    assert_eq!(world.store.index_missing().await.unwrap(), 1);
    index(&world).await;
    assert_eq!(found(&world, "lunch", 0).await.0.len(), 1);
    // It comes to an end.
    while world.store.tidy_index().await.unwrap() {}
    assert_eq!(found(&world, "lunch", 0).await.0.len(), 1);
}

/// Mail and calendars of a server of one's own are at two places: each asks about its own, and both at once about everything.
#[tokio::test]
async fn another_server_asks_about_what_is_lost_with_it_only() {
    let (mut world, name) = one_event(Kind::Files, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, change(&name, "brunch")).await;
    let mail = |host: &str| {
        let server = |port: u16| {
            let port = std::num::NonZeroU16::new(port).unwrap();
            my_mail_model::MailServer::new(host, port, my_mail_model::Encryption::Tls, "me")
                .unwrap()
        };
        let typed = my_mail_model::Origin::Typed;
        my_mail_model::MailServers::new(server(993), server(465), typed)
    };
    let dav = |address: &str| my_mail_model::DavServers {
        calendars: Some(
            my_mail_model::DavServer::new(address, "me", my_mail_model::DavOrigin::Typed).unwrap(),
        ),
        contacts: None,
    };
    let account = world.account;
    let sql = "UPDATE accounts SET provider = 'mail_server', access = 'imap' WHERE id = ?1";
    let key = account.to_string();
    world
        .store
        .step(move |db| db.run(sql, [key]))
        .await
        .unwrap();
    let (here, there) = (dav("https://a.example.com/"), dav("https://b.example.com/"));
    // Where the calendars are was not written down until now.
    let key = account.to_string();
    let begins = "INSERT INTO account_dav_servers (account_id, service, address, login, origin, only_public) \
                  VALUES (?1, 'calendars', 'https://a.example.com/', 'me', 'typed', 0)";
    world
        .store
        .step(move |db| db.run(begins, [key]))
        .await
        .unwrap();

    let store = &world.store;
    let moved = store
        .set_servers(account, mail("one.example.com"), here.clone(), false)
        .await;
    assert!(moved.unwrap().mail);
    let moved = store
        .set_servers(account, mail("two.example.com"), here.clone(), false)
        .await;
    assert_eq!(
        moved.unwrap(),
        crate::MovedServers {
            mail: true,
            ..Default::default()
        }
    );
    assert_eq!(store.waiting_items().await.unwrap().len(), 1);
    for mail in [mail("two.example.com"), mail("three.example.com")] {
        let lost = store.set_servers(account, mail, there.clone(), false).await;
        assert!(
            matches!(lost, Err(crate::StoreError::MailboxNotDone { losses, .. }) if losses.changes == 1)
        );
    }
    let lost = store.set_dav_servers(account, there.clone(), false).await;
    assert!(
        matches!(lost, Err(crate::StoreError::MailboxNotDone { losses, .. }) if losses.changes == 1)
    );
    assert_eq!(store.dav_servers(account).await.unwrap(), here);
    assert_eq!(world.screen().await.len(), 1);
    let always = my_mail_model::TellingChoice::ByMail;
    let set = store.set_telling_choice(account, Some(always)).await;
    set.unwrap();
    let mail_only = store.set_servers(account, mail("four.example.com"), here, false);
    mail_only.await.unwrap();
    let always = [(account, always)];
    assert_eq!(store.telling_choices().await.unwrap(), always);
    let moved = store
        .set_servers(account, mail("three.example.com"), there, true)
        .await
        .unwrap();
    assert!(moved.mail && moved.calendars);
    // "Always do this" was said of the old one.
    assert_eq!(store.telling_choices().await.unwrap(), []);
    assert_eq!(store.waiting_items().await.unwrap(), []);
    assert_eq!(world.screen().await, []);
}

/// A move that failed can be tried again after more was wished of the event: that is wished of it where it is then.
#[tokio::test]
async fn what_was_wished_after_a_failed_move_follows_the_event() {
    for to_far in [false, true] {
        let (mut world, name) = one_event(Kind::Files, "lunch", 10, None).await;
        let event = shown(&world, "lunch").await.event;
        let ItemCall::Move(call) = to_other(&mut world, &name) else {
            panic!()
        };
        let (place, account) = if to_far {
            (2, Some(world.far))
        } else {
            (1, None)
        };
        let to = id(["main", "other", "far"][place]);
        let call = MoveCall {
            account,
            to,
            ..call
        };
        world
            .add(ItemCall::Move(call.clone()), Some(event), None)
            .await;
        let first = only(&world).await.id;
        world
            .store
            .item_change_failed(first, "no".to_owned())
            .await
            .unwrap();
        act(&mut world, 0, event, change(&name, "brunch")).await;
        // The same move once more has nothing to do when the first one is done.
        let again = MoveCall {
            key: world.key(),
            ..call
        };
        world.add(ItemCall::Move(again), Some(event), None).await;
        assert_eq!(world.store.waiting_items().await.unwrap().len(), 3);
        world.store.retry_item_change(first).await.unwrap();
        let mut accounts = Vec::new();
        while world.ask(0, Fate::Fine).await {
            let waiting = world.store.waiting_items().await.unwrap();
            if waiting.iter().all(|one| one.id != first) {
                accounts.extend(waiting.iter().map(|one| one.account));
            }
        }
        // It goes, and is lost, with the account the event is in now.
        assert_eq!(accounts, [account.unwrap_or(world.account)]);
        assert_eq!(world.store.waiting_items().await.unwrap(), []);
        assert_eq!(world.screen().await, [(place, "brunch".to_owned(), 10)]);
        world.sync().await;
        assert_eq!(world.screen().await, [(place, "brunch".to_owned(), 10)]);
    }
}

/// So that everything else gets its turn between two pieces, however large the calendar is that goes.
#[tokio::test]
async fn a_left_calendar_goes_a_piece_at_a_time() {
    let world = World::new(Kind::Files).await;
    let calendar = world.calendars[1].raw();
    let sizes = world.store.step(move |db| {
        db.run(
            "WITH RECURSIVE n (i) AS (VALUES (1) UNION ALL SELECT i + 1 FROM n WHERE i < 60) \
             INSERT INTO events (calendar_id, remote_id, key) SELECT ?1, 'e' || i, '' FROM n",
            [calendar],
        )?;
        db.run(
            "UPDATE calendars SET gone_since = 1 WHERE id = ?1",
            [calendar],
        )?;
        list::leave(db, calendar)?;
        let mut sizes = Vec::new();
        while list::drop_some(db)? {
            let size = "SELECT count(*) FROM events WHERE calendar_id = ?1";
            sizes.push(
                db.first(size, [calendar], |row| row.get::<_, i64>(0))?
                    .unwrap(),
            );
        }
        Ok(sizes)
    });
    assert_eq!(sizes.await.unwrap(), [35, 10, 0, 0]);
    let left = world.store.calendars().await.unwrap();
    assert!(left.iter().all(|one| one.id.raw() != calendar));
}

/// The text a change goes with was lost, and the event was read again: the change keeps the text it is asked with, as the same call
/// may have to be made once more.
#[tokio::test]
async fn a_text_that_was_lost_is_kept_again_for_the_next_try() {
    let (mut world, name) = one_event(Kind::Files, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, change(&name, "brunch")).await;
    let change = only(&world).await.id;
    let lost = world.store.step(|db| db.run("DELETE FROM change_kept", []));
    assert_eq!(lost.await.unwrap(), 1);
    let first = ask(&world, change).await;
    assert!(first.kept.is_some());
    let again = world
        .store
        .item_change_again(change, moment(0), Some("lost".to_owned()), false);
    assert_eq!(again.await.unwrap(), Some(ItemState::Ready));
    let second = ask(&world, change).await;
    assert_eq!((second.call, second.kept), (first.call, first.kept));
}

// Large kept texts.

/// How many files the store has, and how many of them have a row.
async fn files(world: &World) -> (usize, usize) {
    let listed = world.store.contents().list().unwrap().len();
    let rows = world.store.call(|connection, path| {
        crate::db::Db::new(connection, path).count("SELECT count(*) FROM contents", [])
    });
    (listed, usize::try_from(rows.await.unwrap()).unwrap())
}

/// Stores `text` as what is kept of the event `name`.
pub(super) async fn keep_text(world: &World, name: &str, text: &str) {
    keep_event(world, name, 10, Vec::new(), text).await;
}

/// The same, at this hour and with these people.
async fn keep_event(
    world: &World,
    name: &str,
    hour: i64,
    people: Vec<my_mail_model::Invited>,
    text: &str,
) {
    let mut event = EventRecord::of_draft(id(name), &draft_at(hour), &[]);
    event.title = my_mail_model::Subject::new("large");
    event.people = people;
    let page = CalendarPage {
        news: vec![EventNews::Event(Box::new(StoredEvent {
            event,
            kept: Some(Kept::new(text.to_owned())),
            kept_with: None,
        }))],
        cursor: "large".to_owned(),
        is_full: false,
        begins: false,
        unnamed: 0,
        has_more: false,
        stuck: Vec::new(),
    };
    let windows = world.store.calendar_windows(world.calendars[0]);
    let window = windows.await.unwrap()[0].id;
    assert!(
        world
            .store
            .apply_calendar_page(window, page, moment(1))
            .await
            .unwrap()
    );
}

fn draft_at(start: i64) -> EventDraft {
    EventDraft {
        time: time(start),
        says: EventWish::default(),
    }
}

/// Texts at the limit, over it, and one that looks like the name of a file: each comes back as it was.
#[tokio::test]
async fn a_large_text_is_a_file_and_comes_back_as_it_was() {
    let limit = super::super::large::LARGE;
    let disguised = format!("\0{}", "ab".repeat(32));
    for (text, is_file) in [
        ("x".repeat(limit), false),
        ("x".repeat(limit + 1), true),
        (disguised, true),
        ("\0".to_owned(), true),
        (String::new(), false),
    ] {
        let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
        keep_text(&world, &name, &text).await;
        let expected = (usize::from(is_file), usize::from(is_file));
        assert_eq!(files(&world).await, expected, "{} bytes", text.len());
        let event = shown(&world, "large").await.event;
        let open = world.store.open_event(event, None).await.unwrap().unwrap();
        assert_eq!(open.kept.as_ref().unwrap().as_str(), text);
        // A change shares the file, whatever becomes of the event, and hands out the text.
        act(&mut world, 0, event, change(&name, "larger")).await;
        assert_eq!(files(&world).await, expected);
        keep_text(&world, &name, "small").await;
        assert_eq!(files(&world).await, expected, "the change still has it");
        let waiting = only(&world).await.id;
        assert_eq!(ask(&world, waiting).await.kept.unwrap().as_str(), text);
        world
            .store
            .item_change_failed(waiting, String::new())
            .await
            .unwrap();
        world.store.let_item_change_go(waiting).await.unwrap();
        world.store.tidy_bodies(None, false).await.unwrap();
        assert_eq!(files(&world).await, (0, 0));
    }
}

/// A large text of a move's second stage, and of the event at its new place.
#[tokio::test]
async fn what_an_outcome_brings_can_be_large_too() {
    let large = "y".repeat(super::super::large::LARGE + 1);
    let (mut world, name) = one_event(Kind::Files, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    let call = to_other(&mut world, &name);
    world.add(call, Some(event), None).await;
    let waiting = only(&world).await.id;
    ask(&world, waiting).await;
    let next = MoveOutcome::GoesOn(Kept::new(large.clone()));
    end(&world, waiting, ItemOutcome::Move(next)).await;
    assert_eq!(files(&world).await, (1, 1));
    assert_eq!(ask(&world, waiting).await.kept.unwrap().as_str(), large);
}

/// The file is there when it is looked for, and its last event lets it go before the new one is stored. That is an instant, so it is
/// tried at many.
#[tokio::test]
async fn a_file_whose_last_event_goes_meanwhile_is_written_after_all() {
    let world = World::new(Kind::Files).await;
    let large = "x".repeat(large::LARGE + 1);
    for wait in 0..150_u64 {
        keep_text(&world, "one", &large).await;
        let goes = async {
            tokio::time::sleep(std::time::Duration::from_micros(wait * 60)).await;
            keep_text(&world, "one", "small").await;
            world.store.drop_loose_contents().await.unwrap();
        };
        tokio::join!(keep_text(&world, "two", &large), goes);
        assert_eq!(files(&world).await, (1, 1), "{wait}");
        keep_text(&world, "two", "small").await;
        world.store.drop_loose_contents().await.unwrap();
        assert_eq!(files(&world).await, (0, 0), "{wait}");
    }
}

/// Breaks every file there is.
pub(super) fn break_files(world: &World) {
    let root = world.root.path().join("bodies");
    // Where nothing was ever kept, nothing can break.
    let Ok(directories) = std::fs::read_dir(root) else {
        return;
    };
    for directory in directories {
        for file in std::fs::read_dir(directory.unwrap().path()).unwrap() {
            std::fs::write(file.unwrap().path(), "broken").unwrap();
        }
    }
}

/// A broken disk costs no change that was not asked, and one that was is said to have failed.
#[tokio::test]
async fn a_broken_file_is_read_again() {
    let large = "z".repeat(super::super::large::LARGE + 1);
    for was_asked in [false, true] {
        let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
        keep_text(&world, &name, &large).await;
        let event = shown(&world, "large").await.event;
        act(&mut world, 0, event, change(&name, "larger")).await;
        let waiting = only(&world).await.id;
        if was_asked {
            ask(&world, waiting).await;
            let again = world
                .store
                .item_change_again(waiting, moment(0), None, false);
            again.await.unwrap();
        }
        break_files(&world);
        assert_eq!(
            world
                .store
                .ask_item_change(waiting, moment(9))
                .await
                .unwrap(),
            None
        );
        assert_eq!(world.to_read().await, [event]);
        let open = world.store.open_event(event, None).await.unwrap().unwrap();
        assert!(open.has_to_be_read && open.kept.is_none());
        // The very same text once more: it is written, though it is nothing new.
        keep_text(&world, &name, &large).await;
        let open = world.store.open_event(event, None).await.unwrap().unwrap();
        assert_eq!(open.kept.unwrap().as_str(), large);
        assert_eq!(world.to_read().await, []);
        let state = only(&world).await;
        if was_asked {
            // The event is not as it was wished, so it was not done, or was undone since: nobody sends it again unasked.
            assert_eq!(state.state, ItemState::Question);
            assert_eq!(state.problem.as_deref(), Some(FATE_UNKNOWN));
            continue;
        }
        assert_eq!(state.state, ItemState::Ready);
        let asked = ask(&world, waiting).await;
        assert_eq!(
            (asked.kept.unwrap().as_str(), asked.last_at),
            (large.as_str(), None)
        );
    }
}

/// What the user saw is broken on the disk, and somebody else moved the event meanwhile. Nobody knows any more what the change is to be
/// compared with, so the server is not asked, and no guest gets mail, before the user has answered.
#[tokio::test]
async fn what_the_user_saw_is_never_replaced_by_what_is_read_later() {
    let large = "z".repeat(large::LARGE + 1);
    for people in [Vec::new(), record_people()] {
        for work in [change, |name: &str, _: &str| delete(name)] {
            let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
            keep_event(&world, &name, 10, people.clone(), &large).await;
            let event = shown(&world, "large").await.event;
            let work = work(&name, "larger");
            let what = format!("{} guests, {work:?}", people.len());
            act(&mut world, 0, event, work).await;
            let waiting = only(&world).await.id;
            break_files(&world);
            let store = world.store.clone();
            let asked = store.ask_item_change(waiting, moment(9)).await.unwrap();
            assert_eq!(asked, None, "{what}");
            // Theirs: another hour, and another text with it.
            keep_event(&world, &name, 30, people.clone(), "theirs").await;
            assert_eq!(store.items_to_ask(moment(9)).await.unwrap(), [], "{what}");
            let asked = store.ask_item_change(waiting, moment(9)).await.unwrap();
            assert_eq!(asked, None, "{what}");
            let one = only(&world).await;
            assert_eq!(one.state, ItemState::Question, "{what}");
            assert_eq!(one.told, ToldGuests::default(), "{what}");
        }
    }
}

/// Opening an event finds a broken file as well.
#[tokio::test]
async fn opening_an_event_with_a_broken_file_has_it_read_again() {
    let (world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
    keep_text(&world, &name, &"z".repeat(super::super::large::LARGE + 1)).await;
    let event = shown(&world, "large").await.event;
    break_files(&world);
    let open = world.store.open_event(event, None).await.unwrap().unwrap();
    assert!(open.has_to_be_read && open.kept.is_none());
    assert_eq!(open.event.title.as_str(), "large");
    assert_eq!(world.to_read().await, [event]);
}

/// A calendar that vanished with many events comes again, before all of the old one was deleted.
#[tokio::test]
async fn a_calendar_that_was_left_never_mixes_with_one_that_comes_again() {
    let (world, _) = one_event(Kind::Apart, "lunch", 10, None).await;
    let calendar = world.calendars[0];
    // As after a crash between the two.
    let gone = move |db: crate::db::Db<'_>| super::super::list::gone(db, calendar.raw(), moment(1));
    world.store.step(gone).await.unwrap();
    assert_eq!(world.screen().await, []);
    assert_eq!(world.to_read().await, []);
    let record = calendar_record("main", true);
    let other = calendar_record("other", false);
    let put = world
        .store
        .put_calendars(world.account, vec![record, other], 0, moment(2));
    put.await.unwrap();
    let calendars = world.store.calendars().await.unwrap();
    assert_eq!(calendars.len(), 3);
    assert!(calendars.iter().all(|one| one.id != calendar));
    while world.store.index_waiting().await.unwrap() {}
    let left = world.store.call(|connection, path| {
        crate::db::Db::new(connection, path).count("SELECT count(*) FROM events", [])
    });
    assert_eq!(left.await.unwrap(), 0);
}

/// A round that began before our call ends with what the server knew before it: that does not bring the old occurrences back.
#[tokio::test]
async fn a_round_from_before_our_call_does_not_bring_old_occurrences_back() {
    let (mut world, name) = series_there().await;
    let event = shown(&world, "daily").await.event;
    let moved = EventWork::Change {
        seen: EventSeen {
            id: id(&name),
            occurrence: None,
        },
        wish: Box::new(EventWish {
            time: Some(time(12)),
            ..EventWish::default()
        }),
        loses: Box::default(),
    };
    act(&mut world, 0, event, moved).await;
    assert!(world.ask(0, Fate::Fine).await);
    world.count().await;
    let expected = world.server_screen();
    assert_eq!(world.screen().await, expected);
    let window = world
        .store
        .calendar_windows(world.calendars[0])
        .await
        .unwrap()[0]
        .clone();
    let page = CalendarPage {
        news: Vec::new(),
        cursor: window.cursor.clone().unwrap(),
        is_full: false,
        begins: false,
        unnamed: 0,
        has_more: false,
        stuck: Vec::new(),
    };
    assert!(
        world
            .store
            .apply_calendar_page(window.id, page, moment(3))
            .await
            .unwrap()
    );
    world.count().await;
    assert_eq!(world.screen().await, expected);
    world.sync().await;
    world.count().await;
    assert_eq!(world.screen().await, expected);
}

/// A list that only says which occurrence is left out names the series with it.
#[tokio::test]
async fn a_series_named_only_by_what_is_left_out_of_it_stays() {
    let (mut world, name) = one_event(Kind::Apart, "daily", 10, Some((1, 3))).await;
    let window = world
        .store
        .calendar_windows(world.calendars[0])
        .await
        .unwrap()[0]
        .id;
    let left_out = EventNews::LeftOut {
        series: id(&name),
        key: key(10 + 24),
    };
    let page = CalendarPage {
        news: vec![left_out],
        cursor: "full".to_owned(),
        is_full: true,
        begins: true,
        unnamed: 0,
        has_more: false,
        stuck: Vec::new(),
    };
    assert!(
        world
            .store
            .apply_calendar_page(window, page, moment(3))
            .await
            .unwrap()
    );
    world.count().await;
    let expected = [10, 10 + 48].map(|at| (0, "daily".to_owned(), at));
    assert_eq!(world.screen().await, expected);
}

/// The later part of a cut that waits is made of the series, also when somebody deletes that meanwhile.
#[tokio::test]
async fn what_a_waiting_cut_makes_is_worked_out_again_when_the_series_goes() {
    let (mut world, name) = one_event(Kind::Apart, "daily", 10, Some((1, 5))).await;
    let event = shown(&world, "daily").await.event;
    let cut = EventWork::Cut {
        seen: EventSeen {
            id: id(&name),
            occurrence: Some(key(10 + 48)),
        },
        wish: Box::new(EventWish {
            title: Some("later".to_owned()),
            ..EventWish::default()
        }),
        key: world.key(),
    };
    act(&mut world, 0, event, cut).await;
    world.count().await;
    assert_eq!(world.screen().await.len(), 5);
    world.server.delete(&name);
    world.sync().await;
    world.check().await;
}

/// A series at a server that counts, made here, so that the server's word of it as a whole is here too.
async fn series_there() -> (World, String) {
    let mut world = World::new(Kind::There).await;
    world.create(0, "daily", 10, Some((1, 3))).await;
    assert!(world.ask(0, Fate::Fine).await);
    settled(&mut world).await;
    let name = world.server.items.keys().next().unwrap().clone();
    (world, name)
}

async fn settled(world: &mut World) {
    for _ in 0..2 {
        world.sync().await;
        world.count().await;
    }
}

/// Where the server counts, every occurrence has words of its own: those that say what the series says follow what is wished of
/// it at once, and one with another title keeps it.
#[tokio::test]
async fn a_wish_for_a_series_shows_on_all_that_say_nothing_else() {
    let (mut world, name) = series_there().await;
    let one = world.view().await.into_iter().nth(1).unwrap();
    let special = EventWork::Change {
        seen: EventSeen {
            id: world
                .store
                .open_event(one.event, one.key)
                .await
                .unwrap()
                .unwrap()
                .event
                .id,
            occurrence: one.key,
        },
        wish: Box::new(EventWish {
            title: Some("special".to_owned()),
            ..EventWish::default()
        }),
        loses: Box::default(),
    };
    act(&mut world, 0, one.event, special).await;
    assert!(world.ask(0, Fate::Fine).await);
    settled(&mut world).await;
    let titles = async |world: &World| -> Vec<String> {
        world
            .screen()
            .await
            .into_iter()
            .map(|(_, title, _)| title)
            .collect()
    };
    assert_eq!(titles(&world).await, ["daily", "daily", "special"]);
    let event = shown(&world, "daily").await.event;
    act(&mut world, 0, event, change(&name, "renamed")).await;
    assert_eq!(titles(&world).await, ["renamed", "renamed", "special"]);
}

/// What the user changes of one occurrence that has words of its own is said to the server only after it is known where that
/// occurrence goes when the series moves before.
#[tokio::test]
async fn a_move_waits_until_it_is_known_where_a_changed_occurrence_goes() {
    let (mut world, name) = one_event(Kind::Apart, "course", 10, Some((1, 4))).await;
    let event = shown(&world, "course").await.event;
    let one = |title| {
        let mut one = change(&name, title);
        if let EventWork::Change { seen, .. } = &mut one {
            seen.occurrence = Some(key(34));
        }
        one
    };
    act(&mut world, 0, event, one("exam")).await;
    assert!(world.ask(0, Fate::Fine).await);
    settled(&mut world).await;
    let exam = shown(&world, "exam").await.event;
    assert_ne!(exam, event);
    let mut later = change(&name, "");
    if let EventWork::Change { wish, .. } = &mut later {
        **wish = EventWish {
            time: Some(time(12)),
            ..EventWish::default()
        };
    }
    act(&mut world, 0, event, later).await;
    act(&mut world, 0, exam, one("final exam")).await;
    assert_eq!(world.store.items_to_ask(moment(9)).await.unwrap(), []);
    world.count().await;
    let due = world.store.items_to_ask(moment(9)).await.unwrap();
    assert_eq!(due.len(), 1, "the move, and nothing behind it");
    assert!(matches!(&due[0].call, ItemCall::Event(call) if call.work.moves()));
}

/// A deletion takes along what had failed before it. What the user did after it, when it could not be done and the event was there
/// again, is not dropped without a word.
#[tokio::test]
async fn a_deletion_ends_only_what_failed_before_it() {
    for (is_before, left) in [(true, 0), (false, 1)] {
        let (mut world, name) = one_event(Kind::Files, "lunch", 10, None).await;
        let event = shown(&world, "lunch").await.event;
        let works = if is_before {
            [change(&name, "supper"), delete(&name)]
        } else {
            [delete(&name), change(&name, "supper")]
        };
        for work in works {
            act(&mut world, 0, event, work).await;
        }
        let which = i64::from(!is_before);
        let fail = world.store.step(move |db| {
            db.run(
                "UPDATE item_changes SET state = 'failed', problem = 'refused' \
                 WHERE id = (SELECT id FROM item_changes ORDER BY id LIMIT 1 OFFSET ?1)",
                [which],
            )
        });
        assert_eq!(fail.await.unwrap(), 1);
        assert!(world.ask(0, Fate::Fine).await);
        let waiting = world.store.waiting_items().await.unwrap();
        assert_eq!(waiting.len(), left, "failed before: {is_before}");
        assert!(waiting.iter().all(|one| one.state == ItemState::Failed));
    }
}

/// Where the server counts, an occurrence has an id of its own. What the server said of it is of before our change of the series,
/// and its id can be gone: what was wished of it meanwhile names the series, and when the occurrence was planned.
#[tokio::test]
async fn a_wish_for_an_occurrence_names_the_series_once_that_was_changed() {
    let (mut world, name) = series_there().await;
    let one = world.view().await.into_iter().nth(1).unwrap();
    let open = world.store.open_event(one.event, one.key).await.unwrap();
    let own_id = open.unwrap().event.id;
    assert_ne!(own_id, id(&name));
    let first = shown(&world, "daily").await.event;
    act(&mut world, 0, first, change(&name, "renamed")).await;
    act(&mut world, 0, one.event, change(own_id.as_str(), "special")).await;
    assert!(world.ask(0, Fate::Fine).await);
    let ItemCall::Event(call) = only(&world).await.call else {
        panic!()
    };
    let seen = call.work.seen().unwrap();
    assert_eq!((&seen.id, seen.occurrence), (&id(&name), one.key));
    assert!(one.key.is_some());
}

/// Two events can turn out to be one while the answer to a call about the second is still open: that call can't be changed any
/// more, so the other waits, though it is older.
#[tokio::test]
async fn a_call_that_is_open_goes_before_an_older_one() {
    let (mut world, name) = one_event(Kind::Files, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, change(&name, "older")).await;
    act(&mut world, 0, event, change(&name, "younger")).await;
    let ids: Vec<i64> = world
        .store
        .waiting_items()
        .await
        .unwrap()
        .iter()
        .map(|one| one.id.raw())
        .collect();
    let titles = async |world: &World| -> Vec<Option<String>> {
        let due = world.store.items_to_ask(moment(9)).await.unwrap();
        let title = |call: &ItemCall| match call {
            ItemCall::Event(EventCall {
                work: EventWork::Change { wish, .. },
                ..
            }) => wish.title.clone(),
            _ => None,
        };
        due.iter().map(|one| title(&one.call)).collect()
    };
    assert_eq!(titles(&world).await, [Some("older".to_owned())]);
    // As it stands after both became one, and the program ended before the answer came.
    let open = world.store.step(move |db| {
        db.run(
            "UPDATE item_changes SET state = 'asked', began = 1 WHERE id = ?1",
            [ids[1]],
        )?;
        db.run(
            "INSERT INTO handed_out (account_id, name, kind, key, change_id, plan, stage, at) \
             SELECT account_id, 'id:lunch', 'invited', '', id, 0, 0, 1 FROM item_changes WHERE id = ?1",
            [ids[1]],
        )
    });
    assert_eq!(open.await.unwrap(), 1);
    assert_eq!(titles(&world).await, [], "one waits for its answer");
    world.restart().await;
    assert_eq!(titles(&world).await, [Some("younger".to_owned())]);
}

// Meetings that came by mail.

async fn of_uid(world: &World, uid: &str) -> (Vec<i64>, bool) {
    let asked = world.store.events_of_uid(world.account, uid.to_owned());
    let answer = asked.await.unwrap();
    let calendars = answer.found.iter().map(|one| one.calendar.raw());
    (calendars.collect(), answer.is_all)
}

/// Gives `name` a UID of its own in a calendar, as a round brings it.
async fn with_uid(world: &World, calendar: usize, name: &str, uid: &str) {
    let mut event = EventRecord::of_draft(id(name), &draft_at(10), &[]);
    uid.clone_into(&mut event.uid);
    let windows = world
        .store
        .calendar_windows(world.calendars[calendar])
        .await
        .unwrap();
    let page = CalendarPage {
        news: vec![EventNews::Event(Box::new(StoredEvent {
            event,
            kept: Some(Kept::new(String::new())),
            kept_with: None,
        }))],
        cursor: "uid".to_owned(),
        is_full: false,
        begins: false,
        unnamed: 0,
        has_more: false,
        stuck: Vec::new(),
    };
    assert!(
        world
            .store
            .apply_calendar_page(windows[0].id, page, moment(1))
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn an_event_is_found_by_its_uid_in_the_accounts_own_calendars() {
    let mut world = World::new(Kind::Files).await;
    let (main, other) = (world.calendars[0].raw(), world.calendars[1].raw());
    assert_eq!(
        of_uid(&world, "u").await,
        (vec![], false),
        "nothing was read yet"
    );
    world.sync().await;
    assert_eq!(of_uid(&world, "u").await, (vec![], true));
    let long = "u".repeat(100_000);
    for uid in ["u", "U", long.as_str()] {
        with_uid(
            &world,
            0,
            &format!("file{}", uid.len() + usize::from(uid == "U")),
            uid,
        )
        .await;
        assert_eq!(of_uid(&world, uid).await, (vec![main], true));
    }
    // Another account's, one without a name, and one nobody has.
    with_uid(&world, 2, "far", "far").await;
    with_uid(&world, 0, "nameless", "").await;
    for uid in ["far", "", "nobody"] {
        assert_eq!(of_uid(&world, uid).await, (vec![], true), "{uid}");
    }
    // In two calendars nobody can say which; a colleague's does not count.
    with_uid(&world, 1, "copy", "u").await;
    assert_eq!(of_uid(&world, "u").await, (vec![main, other], true));
    let shared = calendar_record("shared", false);
    let shared = world
        .store
        .open_calendar(world.account, shared)
        .await
        .unwrap();
    let wish = window(0, DAYS, true);
    world
        .store
        .put_calendar_window(shared, wish, moment(1))
        .await
        .unwrap();
    assert_eq!(of_uid(&world, "u").await, (vec![main, other], true));
    // Nor one whose events the user may only read.
    let mut records = [
        calendar_record("main", true),
        calendar_record("other", false),
    ];
    records[1].calendar.rights.change = false;
    for (expected, record) in [
        (vec![main], records[1].clone()),
        (vec![main, other], calendar_record("other", false)),
    ] {
        let records = vec![records[0].clone(), record];
        world
            .store
            .put_calendars(world.account, records, 0, moment(1))
            .await
            .unwrap();
        assert_eq!(of_uid(&world, "u").await, (expected, true));
    }
    // It takes another name, and goes.
    with_uid(&world, 1, "copy", "v").await;
    assert_eq!(of_uid(&world, "u").await.0, [main]);
    let gone = vec![EventNews::Removed(id("file1"))];
    let deleted = world.store.put_read_event(world.calendars[0], gone);
    deleted.await.unwrap();
    assert_eq!(of_uid(&world, "u").await.0, [0_i64; 0]);
}

/// A server that counts says only what is in its window, and a series there is each of its occurrences: named once.
#[tokio::test]
async fn what_a_counting_server_does_not_name_may_be_there() {
    let (world, _) = series_there().await;
    assert_eq!(of_uid(&world, "nobody").await, (vec![], false));
    let update = world.store.step(|db| {
        db.run(
            "UPDATE event_texts SET uid = ?1",
            [super::super::by_mail::hash_of("same")],
        )
    });
    assert!(update.await.unwrap() > 1, "each occurrence has the name");
    assert_eq!(of_uid(&world, "same").await.0.len(), 1);
}

fn by_mail(series: &str, is_checked: bool) -> MeetingByMail {
    MeetingByMail {
        series: Some(series.to_owned()),
        delegates: "[]".to_owned(),
        is_checked,
        answer: None,
        last_at: Some(moment(0)),
    }
}

/// What the organiser said is not overwritten by whoever copies the name of the meeting.
#[tokio::test]
async fn a_stranger_does_not_replace_what_the_organiser_said() {
    let world = World::new(Kind::Files).await;
    let account = world.account;
    let put = async |meeting: MeetingByMail| {
        let put = world
            .store
            .remember_meeting(account, "u".to_owned(), meeting, moment(1));
        put.await.unwrap()
    };
    let get = async |uid: &str| {
        world
            .store
            .meeting_by_mail(account, uid.to_owned())
            .await
            .unwrap()
    };
    assert_eq!(get("u").await, None);
    assert!(put(by_mail("one", false)).await);
    let answered = MeetingByMail {
        answer: Some(Answer::Accepted),
        ..by_mail("two", false)
    };
    assert!(put(answered).await);
    // The answer is the user's, and stays when more is heard of the meeting.
    assert!(put(by_mail("three", true)).await);
    let expected = MeetingByMail {
        answer: Some(Answer::Accepted),
        ..by_mail("three", true)
    };
    assert_eq!(get("u").await.as_ref(), Some(&expected));
    assert!(!put(by_mail("a stranger's", false)).await);
    assert_eq!(get("u").await, Some(expected));
    assert_eq!(get("U").await, None);
    // Of the largest there is nothing, not something old.
    let large = |size: usize| by_mail(&"x".repeat(size - 2), true);
    assert!(put(large(MAX_REMEMBERED)).await);
    assert!(!put(large(MAX_REMEMBERED + 1)).await);
    assert_eq!(get("u").await, None);
    let nameless = by_mail("nameless", true);
    let nameless = world
        .store
        .remember_meeting(account, String::new(), nameless, moment(1));
    assert!(!nameless.await.unwrap());
}

#[tokio::test]
async fn a_meeting_is_forgotten_a_year_after_it_ended() {
    let world = World::new(Kind::Files).await;
    let endless = MeetingByMail {
        last_at: None,
        ..by_mail("endless", true)
    };
    for (uid, meeting) in [("once", by_mail("once", true)), ("endless", endless)] {
        let put = world
            .store
            .remember_meeting(world.account, uid.to_owned(), meeting, moment(1));
        assert!(put.await.unwrap());
    }
    let forget = async |hours: i64| {
        world
            .store
            .forget_old_meetings(moment(hours))
            .await
            .unwrap()
    };
    assert_eq!(forget(366 * 24).await, 0);
    // One without an end goes by its last change, an hour after day 0.
    assert_eq!(forget(366 * 24 + 1).await, 1);
    assert_eq!(forget(366 * 24 + 2).await, 1);
    let far = MeetingByMail {
        last_at: Some(moment(9_000 * 366 * 24)),
        ..by_mail("far", false)
    };
    let put = world
        .store
        .remember_meeting(world.account, "far".to_owned(), far, moment(1));
    assert!(put.await.unwrap());
    assert_eq!(forget(366 * 24 + 1).await, 0);
    assert_eq!(forget(366 * 24 + 2).await, 1);
}

/// Strangers can send any number of invitations: they push out each other, and nothing that was checked.
#[tokio::test]
async fn strangers_cannot_fill_what_is_remembered_of_meetings() {
    let world = World::new(Kind::Files).await;
    let put = async |uid: String, is_checked: bool, at: i64| {
        let meeting = by_mail(&uid, is_checked);
        let put = world
            .store
            .remember_meeting(world.account, uid, meeting, moment(at));
        put.await.unwrap()
    };
    let is_there = async |uid: &str| {
        let found = world.store.meeting_by_mail(world.account, uid.to_owned());
        found.await.unwrap().is_some()
    };
    assert!(put("ours".to_owned(), true, 1).await);
    for number in 0..i64::from(MOST_REMEMBERED) {
        assert!(put(format!("s{number}"), false, 2 + number).await);
    }
    assert!(is_there("ours").await);
    assert!(!is_there("s0").await);
    assert!(is_there("s1").await);
    let store = &world.store;
    let of_other = by_mail("other", false);
    let put_far = store.remember_meeting(world.far, "other".to_owned(), of_other, moment(1));
    assert!(put_far.await.unwrap(), "each account has its own");
    assert!(put("ours too".to_owned(), true, 1).await);
    assert!(!is_there("s1").await);
}

/// Their bytes are limited, too.
#[tokio::test]
async fn long_invitations_push_out_the_older_ones() {
    let world = World::new(Kind::Files).await;
    let put = async |uid: String, is_checked: bool, at: i64| {
        let meeting = MeetingByMail {
            series: Some("x".repeat(MAX_REMEMBERED - 100)),
            delegates: String::new(),
            ..by_mail(&uid, is_checked)
        };
        let put = world
            .store
            .remember_meeting(world.account, uid, meeting, moment(at));
        put.await.unwrap()
    };
    for number in 0..129 {
        assert!(put(format!("m{number}"), true, number).await);
    }
    let first = world.store.meeting_by_mail(world.account, "m0".to_owned());
    assert_eq!(first.await.unwrap(), None);
    let second = world.store.meeting_by_mail(world.account, "m1".to_owned());
    assert!(second.await.unwrap().is_some());
    // There is no room for one nobody checked, and it is said so.
    assert!(!put("stranger".to_owned(), false, 999).await);
}

/// Rounds of another window, which know nothing of the occurrences in the main one, do not bring the old ones back.
#[tokio::test]
async fn rounds_of_another_window_do_not_bring_old_occurrences_back() {
    let (mut world, name) = series_there().await;
    let event = shown(&world, "daily").await.event;
    let look = window(300, 307, false);
    let calendar = world.calendars[0];
    let windows = world
        .store
        .put_calendar_window(calendar, look, moment(1))
        .await
        .unwrap();
    let look = windows[1].id;
    let moved = EventWork::Change {
        seen: EventSeen {
            id: id(&name),
            occurrence: None,
        },
        wish: Box::new(EventWish {
            time: Some(time(12)),
            ..EventWish::default()
        }),
        loses: Box::default(),
    };
    act(&mut world, 0, event, moved).await;
    assert!(world.ask(0, Fate::Fine).await);
    world.count().await;
    let expected = world.server_screen();
    assert_eq!(world.screen().await, expected);
    for round in 0..2 {
        let page = CalendarPage {
            news: Vec::new(),
            cursor: "x".to_owned(),
            is_full: round == 0,
            begins: round == 0,
            unnamed: 0,
            has_more: false,
            stuck: Vec::new(),
        };
        assert!(
            world
                .store
                .apply_calendar_page(look, page, moment(3))
                .await
                .unwrap()
        );
        world.count().await;
        assert_eq!(world.screen().await, expected, "after round {round}");
    }
    // What is done with one of them goes with what is kept of the series now, not with what was kept of it before.
    let one = world.view().await.into_iter().nth(1).unwrap();
    let part = world.store.open_event(one.event, one.key).await.unwrap();
    let row = world.store.open_event(event, None).await.unwrap();
    assert_eq!(part.unwrap().kept, row.unwrap().kept);
}

/// While a change is on its way it is said to be due: whoever asks has to know what he asked for.
#[tokio::test]
async fn what_is_on_its_way_is_not_handed_out_twice() {
    let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, change(&name, "dinner")).await;
    let now = world.tick();
    let due = world.store.items_to_ask(now).await.unwrap();
    assert!(
        world
            .store
            .ask_item_change(due[0].id, now)
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(world.store.items_to_ask(now).await.unwrap(), []);
    let twice = world.store.ask_item_change(due[0].id, now).await.unwrap();
    assert_eq!(twice, None);
    // The work of another account that begins says nothing of it; that of its own finds it open.
    let store = &world.store;
    assert_eq!(store.item_changes_after_start(world.far).await.unwrap(), 0);
    assert_eq!(store.items_to_ask(now).await.unwrap(), []);
    let own = store.item_changes_after_start(world.account).await;
    assert_eq!(own.unwrap(), 1);
    let again = store.items_to_ask(now).await.unwrap();
    assert!(again[0].is_open);
    let asked = store.ask_item_change(due[0].id, now).await.unwrap();
    assert_eq!(asked.unwrap().last_at, Some(now));
}

/// An event goes from what one window has to what another one has. That one can be read first: what the first says of it then is
/// that it is gone, and the second does not say it again.
#[tokio::test]
async fn an_event_that_went_from_one_window_to_another_stays() {
    for is_later_first in [false, true] {
        let mut world = World::with_windows(Kind::There, true).await;
        let single = world.server.create(Item::new(0, "lunch", 10, None));
        let series = world.server.create(Item::new(0, "daily", 11, Some((1, 3))));
        world.sync().await;
        world.server.change(&single, |item| item.start += 10 * 24);
        world.server.change(&series, |item| item.start += 10 * 24);
        for which in if is_later_first { [1, 0] } else { [0, 1] } {
            while world.page(0, which, 7).await {}
        }
        world.count().await;
        assert_eq!(world.screen().await, world.server_screen());
        // Deleted, it is gone in either.
        world.server.delete(&single);
        world.server.delete(&series);
        for which in if is_later_first { [1, 0] } else { [0, 1] } {
            while world.page(0, which, 7).await {}
        }
        assert_eq!(world.screen().await, []);
    }
}

/// What lies in two windows that overlap is gone when either says so.
#[tokio::test]
async fn an_event_in_two_windows_goes_when_it_was_deleted() {
    let mut world = World::with_windows(Kind::There, true).await;
    let calendar = world.calendars[0];
    // The main one goes on into what the other has.
    let wish = window(-10, 15, true);
    let put = world.store.put_calendar_window(calendar, wish, moment(1));
    assert_eq!(put.await.unwrap().len(), 2);
    let single = world.server.create(Item::new(0, "lunch", 10 * 24, None));
    world.sync().await;
    assert_eq!(world.screen().await.len(), 1);
    world.server.delete(&single);
    while world.page(0, 0, 7).await {}
    assert_eq!(world.screen().await, []);
}

/// Each window speaks for itself after our own call: what one says is taken at once, the other still goes by what we counted.
#[tokio::test]
async fn after_our_call_each_window_speaks_for_what_lies_in_it() {
    let mut world = World::with_windows(Kind::There, true).await;
    world.create(0, "daily", 10, Some((1, 12))).await;
    assert!(world.ask(0, Fate::Fine).await);
    settled(&mut world).await;
    let name = world.server.items.keys().next().unwrap().clone();
    let event = shown(&world, "daily").await.event;
    let moved = EventWork::Change {
        seen: EventSeen {
            id: id(&name),
            occurrence: None,
        },
        wish: Box::new(EventWish {
            time: Some(time(12)),
            ..EventWish::default()
        }),
        loses: Box::default(),
    };
    act(&mut world, 0, event, moved).await;
    assert!(world.ask(0, Fate::Fine).await);
    world.count().await;
    assert_eq!(world.screen().await, world.server_screen());
    // Somebody takes one out in what the first window has, and one in what the second has.
    world.server.change(&name, |item| {
        item.own
            .insert(12 + 2 * 24, Some(("early".to_owned(), 100)));
        item.own
            .insert(12 + 10 * 24, Some(("late".to_owned(), 11 * 24)));
    });
    for which in [0, 1] {
        for _ in 0..2 {
            while world.page(0, which, 7).await {}
            world.count().await;
            world.check().await;
        }
        let has = |title: &str, screen: &[(usize, String, i64)]| {
            screen.iter().any(|(_, one, _)| one == title)
        };
        let screen = world.screen().await;
        assert!(has("early", &screen));
        assert_eq!(has("late", &screen), which == 1);
        assert_eq!(screen.len(), 12);
    }
    assert_eq!(world.screen().await, world.server_screen());
}

/// One series nothing can be said about does not keep the others from being counted.
#[tokio::test]
async fn a_row_without_any_text_keeps_no_other_from_being_counted() {
    let mut world = World::new(Kind::Apart).await;
    let strange = world.server.create(Item::new(0, "strange", 9, None));
    world.sync().await;
    let marked = world.store.step(move |db| {
        db.run(
            "UPDATE events SET to_count = 1, is_hidden = 1 WHERE remote_id = ?1",
            [&strange],
        )?;
        db.run("DELETE FROM event_texts", [])
    });
    assert_eq!(marked.await.unwrap(), 1);
    world.server.create(Item::new(0, "daily", 10, Some((1, 3))));
    while world.page(0, 0, 7).await {}
    let found = world.store.events_to_count(1).await.unwrap();
    assert_eq!(found.len(), 1);
    assert!(matches!(
        found[0].what,
        my_mail_model::Counting::Series { .. }
    ));
}

/// A file that already waits for the clean-up can lose its last event once more: that is no error.
#[tokio::test]
async fn a_file_that_already_waits_for_the_clean_up_is_let_go_again() {
    let world = World::new(Kind::Files).await;
    let large = "x".repeat(large::LARGE + 1);
    keep_text(&world, "one", &large).await;
    world
        .store
        .step(|db| {
            db.run(
                "INSERT INTO loose_contents (hash) SELECT hash FROM contents",
                [],
            )
        })
        .await
        .unwrap();
    keep_text(&world, "one", "small").await;
    world.store.drop_loose_contents().await.unwrap();
    assert_eq!(files(&world).await, (0, 0));
}

/// The same for the text that goes with a change.
#[tokio::test]
async fn a_file_that_already_waits_is_let_go_by_a_change_too() {
    let mut world = World::new(Kind::Files).await;
    let large = "x".repeat(large::LARGE + 1);
    keep_text(&world, "one", &large).await;
    let event = shown(&world, "large").await.event;
    act(&mut world, 0, event, change("one", "small")).await;
    let waiting = only(&world).await.id.raw();
    let let_go = world.store.step(move |db| {
        db.run(
            "INSERT INTO loose_contents (hash) SELECT hash FROM contents",
            [],
        )?;
        let has_file = db.exists("SELECT 1 FROM change_kept WHERE file IS NOT NULL", [])?;
        changes::keep(db, waiting, Some(&Kept::new("small".to_owned())))?;
        Ok(has_file)
    });
    assert!(let_go.await.unwrap());
    world.store.drop_loose_contents().await.unwrap();
    assert_eq!(files(&world).await, (1, 1), "the event has it still");
}

/// What was written in a form, about this event or a new one.
fn written(world: &World, event: Option<EventId>) -> EventDraftRow {
    EventDraftRow {
        id: None,
        account: world.account,
        calendar: Some(world.calendars[0]),
        event,
        is_change: event.is_some(),
        fields: "{\"title\":1}".to_owned(),
        time: OccurrenceTime::Timed(moment(1), moment(2)),
        files: Vec::new(),
        changed_at: moment(3),
    }
}

#[tokio::test]
async fn what_was_written_is_sent_once_and_undo_brings_it_back() {
    let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    let row = written(&world, Some(event));
    let draft = world.store.keep_event_draft(row.clone()).await.unwrap();
    let row = EventDraftRow {
        id: Some(draft),
        ..row
    };
    let work = change(&name, "dinner");
    let call = world.event_call(0, work);
    let kept = world.store.open_event(event, None).await.unwrap();
    let new = NewItemChange {
        account: world.account,
        call,
        kept: kept.unwrap().kept,
    };
    let sight = world.store.event_sight(event).await.unwrap().unwrap();
    let send = |seen| {
        let store = world.store.clone();
        let new = new.clone();
        async move {
            store
                .send_event_draft(draft, new, seen, Some(moment(9)))
                .await
        }
    };
    let ItemsAdded::Step(step) = send(Some((event, sight.clone()))).await.unwrap() else {
        panic!("it is stored")
    };
    assert_eq!(world.store.event_drafts().await.unwrap(), []);
    // Pressed twice: nobody hears of it twice.
    let again = send(Some((event, sight.clone()))).await.unwrap();
    assert_eq!(again, ItemsAdded::Gone);
    assert_eq!(send(None).await.unwrap(), ItemsAdded::Gone);
    assert_eq!(world.store.waiting_items().await.unwrap().len(), 1);

    let back = world.store.undo_sent_draft(step).await;
    assert_eq!(back.unwrap(), (true, Some(draft)));
    assert_eq!(
        world.store.event_drafts().await.unwrap(),
        std::slice::from_ref(&row)
    );
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
    let back = world.store.undo_sent_draft(step).await;
    assert_eq!(back.unwrap(), (false, None), "it was taken back already");

    // Somebody else wrote to the event: nothing is stored, and what was written stays.
    world
        .server
        .change(&name, |item| "supper".clone_into(&mut item.title));
    world.sync().await;
    let send = world
        .store
        .send_event_draft(draft, new, Some((event, sight)), None);
    assert_eq!(send.await.unwrap(), ItemsAdded::Changed);
    assert_eq!(
        world.store.event_drafts().await.unwrap(),
        std::slice::from_ref(&row)
    );
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
}

/// What only waits for Undo is no draft any more, and it goes when the change is handed out or let go.
#[tokio::test]
async fn what_was_sent_waits_for_undo_as_long_as_there_is_one() {
    let mut world = World::new(Kind::Apart).await;
    let mut send = Vec::new();
    for number in [4, 5] {
        let draft = world.store.keep_event_draft(written(&world, None)).await;
        let work = EventWork::Create {
            key: world.key(),
            draft: Box::new(EventDraft {
                time: time(number),
                says: EventWish::default(),
            }),
        };
        let new = NewItemChange {
            account: world.account,
            call: world.event_call(0, work),
            kept: None,
        };
        let adding = world
            .store
            .send_event_draft(draft.unwrap(), new, None, Some(moment(9)));
        let ItemsAdded::Step(step) = adding.await.unwrap() else {
            panic!("it is stored")
        };
        send.push(step);
    }
    let kept = async |world: &World| {
        let count = "SELECT count(*) FROM event_drafts WHERE sent_step IS NOT NULL";
        let count = world.store.step(|db| db.count(count, []));
        count.await.unwrap()
    };
    assert_eq!(kept(&world).await, 2);
    let losses = world.store.not_on_server(world.account).await.unwrap();
    assert_eq!(losses.event_drafts, 0, "the change is counted already");
    assert!(world.store.undo_item_step(send[0]).await.unwrap());
    assert_eq!(kept(&world).await, 1);
    let state = "UPDATE item_changes SET state = 'ready'";
    world.store.step(|db| db.run(state, [])).await.unwrap();
    assert_eq!(kept(&world).await, 0);
    let back = world.store.undo_sent_draft(send[1]).await.unwrap();
    assert_eq!(back, (false, None));
}

/// Its time for Undo is over: there is no draft beside what was sent.
#[tokio::test]
async fn what_is_on_its_way_does_not_come_back() {
    let mut world = World::new(Kind::Apart).await;
    let row = written(&world, None);
    let draft = world.store.keep_event_draft(row.clone()).await.unwrap();
    let key = world.key();
    let work = EventWork::Create {
        key,
        draft: Box::new(EventDraft {
            time: time(4),
            says: EventWish::default(),
        }),
    };
    let new = NewItemChange {
        account: world.account,
        call: world.event_call(0, work),
        kept: None,
    };
    let sent = world.store.send_event_draft(draft, new, None, None).await;
    let ItemsAdded::Step(step) = sent.unwrap() else {
        panic!("it is stored")
    };
    let back = world.store.undo_sent_draft(step).await;
    assert_eq!(back.unwrap(), (false, None));
    assert_eq!(world.store.event_drafts().await.unwrap(), []);
}

/// A calendar and an event that went meanwhile are none, and what was written is kept without them.
#[tokio::test]
async fn what_is_written_outlives_its_event_and_its_calendar() {
    let (mut world, name) = one_event(Kind::Apart, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    world.server.delete(&name);
    world.sync().await;
    let row = written(&world, Some(event));
    let draft = world.store.keep_event_draft(row).await.unwrap();
    let kept = world.store.event_drafts().await.unwrap();
    assert_eq!((kept[0].id, kept[0].event), (Some(draft), None));
    assert!(kept[0].is_change, "it is never sent as a new one unasked");
}

/// "This one and all later ones" of a series, stopped as it would be a change of the whole series by now. The later part has another
/// title since then. What stands in its place, and what waits.
async fn cut_with_a_later_change() -> (World, String, EventId, Vec<WaitingItem>) {
    let (mut world, name) = one_event(Kind::Apart, "daily", 10, Some((1, 5))).await;
    let event = shown(&world, "daily").await.event;
    let cut = EventWork::Cut {
        seen: EventSeen {
            id: id(&name),
            occurrence: Some(key(10 + 48)),
        },
        wish: Box::new(EventWish {
            title: Some("later".to_owned()),
            ..EventWish::default()
        }),
        key: world.key(),
    };
    act(&mut world, 0, event, cut).await;
    world.count().await;
    let stopped = only(&world).await.id;
    let made = shown(&world, "later").await.event;
    let open = world.store.open_event(made, None).await.unwrap();
    let asks = world
        .store
        .item_change_question(stopped, "whole_series".to_owned());
    asks.await.unwrap();
    let made_id = open.unwrap().event.id;
    act(&mut world, 0, made, change(made_id.as_str(), "newer")).await;
    let waiting = world.store.waiting_items().await.unwrap();
    assert_eq!(waiting.len(), 2);
    assert_eq!(waiting[0].needed_by, [waiting[1].id]);
    (world, name, event, waiting)
}

/// The same for the whole series, as it is known now.
async fn of_the_whole(world: &mut World, stopped: &WaitingItem, name: &str) -> NewItemChange {
    NewItemChange {
        account: stopped.account,
        call: world.event_call(0, change(name, "whole")),
        kept: world.store.item_kept(stopped.id).await.unwrap(),
    }
}

#[tokio::test]
async fn what_was_made_to_the_part_of_a_cut_goes_only_with_a_yes() {
    let (mut world, name, _, before) = cut_with_a_later_change().await;
    let whole = of_the_whole(&mut world, &before[0], &name).await;
    let screen = world.screen().await;
    let exchange = |others| {
        world
            .store
            .exchange_item_change(before[0].id, whole.clone(), others)
    };
    // Whoever was told of nothing, or of something else, was not asked.
    for others in [Vec::new(), vec![before[0].id]] {
        assert_eq!(exchange(others).await.unwrap(), Exchanged::MoreGoes);
        assert_eq!(world.store.waiting_items().await.unwrap(), before);
        assert_eq!(world.screen().await, screen);
    }
    let exchanged = exchange(before[0].needed_by.clone()).await.unwrap();
    assert!(matches!(exchanged, Exchanged::Added(ItemsAdded::Step(_))));
    let left = only(&world).await;
    assert_eq!(left.call, whole.call);
    world.count().await;
    let screen = world.screen().await;
    let titles: Vec<_> = screen.iter().map(|(_, title, _)| title.as_str()).collect();
    assert_eq!(titles, ["whole"; 5]);
    // It is over: once more takes nothing away.
    let again = world
        .store
        .exchange_item_change(before[0].id, whole, Vec::new());
    assert_eq!(again.await.unwrap(), Exchanged::TooLate);
    assert_eq!(only(&world).await.id, left.id);
}

/// Both or neither: where the other one can't be stored, the first one stands as it stood, with what was made on top of it.
#[tokio::test]
async fn a_change_whose_place_cannot_be_taken_stays() {
    let (mut world, name, event, before) = cut_with_a_later_change().await;
    let others = before[0].needed_by.clone();
    let screen = world.screen().await;
    let nowhere = of_the_whole(&mut world, &before[0], "nowhere").await;
    let exchanged = world
        .store
        .exchange_item_change(before[0].id, nowhere, others.clone());
    assert_eq!(exchanged.await.unwrap(), Exchanged::Added(ItemsAdded::Gone));
    assert_eq!(world.store.waiting_items().await.unwrap(), before);
    assert_eq!(world.screen().await, screen);

    // The series is to go to another calendar, which waits behind the cut.
    let call = to_other(&mut world, &name);
    let added = world.add(call, Some(event), None).await;
    assert!(matches!(added, ItemsAdded::Step(_)));
    let before = world.store.waiting_items().await.unwrap();
    assert_eq!((before.len(), &before[0].needed_by), (3, &others));
    let screen = world.screen().await;
    let whole = of_the_whole(&mut world, &before[0], &name).await;
    let exchanged = world
        .store
        .exchange_item_change(before[0].id, whole, others);
    assert_eq!(
        exchanged.await.unwrap(),
        Exchanged::Added(ItemsAdded::StillMoving)
    );
    assert_eq!(world.store.waiting_items().await.unwrap(), before);
    assert_eq!(world.screen().await, screen);
}
