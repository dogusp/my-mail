//! What a review found, each by itself: a call nobody knows the end of, other zone rules, far too much of something, a series that
//! cannot be counted, and accounts that are on their way out.

use std::sync::Arc;

use my_mail_model::{
    Answer, CalendarRecord, Clock, EventKind, EventNews, EventOutcome, EventRecord, EventSaved,
    EventSeen, EventTime, EventWork, Kept, LocalTime, MoveCall, OccurrenceRow, OccurrenceTime,
    Repeats, Reply, StoredEvent, Telling, Timestamp, Told,
};

use super::super::*;
use super::cases::{
    act, ask, break_files, change, delete, end, looks_for, one_event, only, shown, to_other,
};
use super::world::{Fate, Item, Kind, World, id, key, moment, record, span, window};
use crate::Store;

/// An event as the server says it, with this as what is kept of it.
pub(super) fn said(
    name: &str,
    kept: Option<&str>,
    set: impl FnOnce(&mut EventRecord),
) -> EventNews {
    let mut event = record(&id(name), name, 10, EventKind::Single);
    event.description = Some(my_mail_model::Description::Plain("about it".to_owned()));
    set(&mut event);
    EventNews::Event(Box::new(StoredEvent {
        event,
        kept: kept.map(|kept| Kept::new(kept.to_owned())),
        kept_with: None,
    }))
}

pub(super) fn page(news: Vec<EventNews>, cursor: &str) -> CalendarPage {
    CalendarPage {
        news,
        cursor: cursor.to_owned(),
        is_full: false,
        begins: false,
        unnamed: 0,
        has_more: false,
        stuck: Vec::new(),
    }
}

pub(super) async fn put(world: &World, page: CalendarPage) {
    let windows = world.store.calendar_windows(world.calendars[0]);
    let window = windows.await.unwrap()[0].id;
    let put = world.store.apply_calendar_page(window, page, moment(1));
    assert!(put.await.unwrap());
}

/// `work` was asked of the server, nobody knows how that ended, and the file with what is kept of the event broke.
async fn lost(work: impl Fn(&str) -> EventWork) -> World {
    let mut world = World::new(Kind::Apart).await;
    let large = "k".repeat(super::super::large::LARGE + 1);
    put(&world, page(vec![said("lunch", Some(&large), |_| {})], "1")).await;
    let event = shown(&world, "lunch").await.event;
    let ItemCall::Event(call) = world.event_call(0, work("lunch")) else {
        panic!()
    };
    let call = ItemCall::Event(my_mail_model::EventCall {
        telling: Telling::People,
        ..call
    });
    world.add(call, Some(event), None).await;
    let waiting = only(&world).await.id;
    ask(&world, waiting).await;
    let again = world
        .store
        .item_change_again(waiting, moment(0), None, false);
    again.await.unwrap();
    break_files(&world);
    let asked = world.store.ask_item_change(waiting, moment(9));
    assert_eq!(asked.await.unwrap(), None);
    let state = only(&world).await;
    assert_eq!(state.state, ItemState::Failed);
    assert_eq!(state.problem.as_deref(), Some(KEPT_LOST));
    assert_eq!(world.to_read().await, [event]);
    // Trying again looks for it, and sends nothing.
    world.store.retry_item_change(waiting).await.unwrap();
    assert_eq!(only(&world).await.state, ItemState::Failed);
    assert_eq!(world.store.items_to_ask(moment(99)).await.unwrap(), []);
    assert_eq!(world.to_read().await, [event]);
    world
}

pub(super) async fn read(world: &World, news: EventNews) {
    let put = world.store.put_read_event(world.calendars[0], vec![news]);
    put.await.unwrap();
}

fn seen(name: &str) -> EventSeen {
    EventSeen {
        id: id(name),
        occurrence: None,
    }
}

pub(super) fn accept(name: &str) -> EventWork {
    EventWork::Answer {
        seen: seen(name),
        reply: Reply::new(Answer::Accepted),
    }
}

/// Whoever was to be told may have been, and it is said so; the call is never made a second time by itself.
#[tokio::test]
async fn what_was_done_after_all_is_over_and_nobody_knows_who_heard() {
    let world = lost(|name| change(name, "dinner")).await;
    let done = said("lunch", Some("2"), |event| {
        event.title = my_mail_model::Subject::new("dinner");
    });
    read(&world, done).await;
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
    let row = shown(&world, "dinner").await;
    assert_eq!(row.waits, Waits::Nothing);
    let open = world.store.open_event(row.event, None).await.unwrap();
    assert!(open.unwrap().told_unknown);

    let world = lost(accept).await;
    let done = said("lunch", Some("2"), |event| {
        event.answer = Some(Answer::Accepted);
    });
    // A round says it just as well.
    put(&world, page(vec![done], "2")).await;
    assert_eq!(world.store.waiting_items().await.unwrap(), []);

    let world = lost(delete).await;
    read(&world, EventNews::Removed(id("lunch"))).await;
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
    assert_eq!(world.screen().await, []);
}

/// It is not as it was wished: the user decides, and then the server is still asked as if it could have been done.
#[tokio::test]
async fn what_may_not_have_been_done_is_the_users_to_decide() {
    for work in [
        (|name| change(name, "dinner")) as fn(&str) -> EventWork,
        accept,
        delete,
    ] {
        let world = lost(work).await;
        read(&world, said("lunch", Some("2"), |_| {})).await;
        let state = only(&world).await;
        assert_eq!(state.state, ItemState::Question);
        assert_eq!(state.problem.as_deref(), Some(FATE_UNKNOWN));
        assert_eq!(world.store.items_to_ask(moment(99)).await.unwrap(), []);
        let kept = Some(Kept::new("2".to_owned()));
        let anew = world
            .store
            .replace_item_change(state.id, state.call, kept.clone());
        assert!(anew.await.unwrap());
        let asked = ask(&world, state.id).await;
        assert!(asked.last_at.is_some(), "it is looked for first");
        assert_eq!(asked.kept, kept);
    }
    let world = lost(|name| change(name, "dinner")).await;
    read(&world, EventNews::Removed(id("lunch"))).await;
    let state = only(&world).await;
    assert_eq!(state.state, ItemState::Failed);
    assert_eq!(state.problem.as_deref(), Some(GONE));
}

/// Nobody has to press "Try again" first: whatever takes the place of a call that may have been done is looked for, until the
/// server answers.
#[tokio::test]
async fn what_takes_the_place_of_a_lost_call_is_looked_for_first() {
    let world = lost(accept).await;
    let state = only(&world).await;
    let store = &world.store;
    let kept = || Some(Kept::new("2".to_owned()));
    let anew = store.replace_item_change(state.id, state.call.clone(), kept());
    assert!(anew.await.unwrap());
    let first = ask(&world, state.id).await.last_at;
    assert!(first.is_some());
    // The engine ends, and the answer is lost once more.
    let account = world.account;
    assert_eq!(store.item_changes_after_start(account).await.unwrap(), 1);
    assert!(ask(&world, state.id).await.last_at.is_some());
    // The server says no, which says nothing about the time before: another call is still looked for first.
    store
        .item_change_failed(state.id, "refused".to_owned())
        .await
        .unwrap();
    let anew = store.replace_item_change(state.id, state.call, kept());
    assert!(anew.await.unwrap());
    assert!(ask(&world, state.id).await.last_at.is_some());
}

/// Five answers that say nothing about what was done, and then the user decides: that is no reason to invite anew.
#[tokio::test]
async fn what_was_given_up_without_knowing_is_looked_for_first() {
    let mut world = World::new(Kind::Apart).await;
    put(&world, page(vec![said("lunch", Some("1"), |_| {})], "1")).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, accept("lunch")).await;
    let waiting = only(&world).await.id;
    let store = &world.store;
    for _ in 0..MOST_TRIES {
        ask(&world, waiting).await;
        let again = store.item_change_again(waiting, moment(0), Some("500".to_owned()), true);
        again.await.unwrap();
    }
    let state = only(&world).await;
    assert_eq!(state.state, ItemState::Failed);
    let anew = store.replace_item_change(waiting, state.call, Some(Kept::new("2".to_owned())));
    assert!(anew.await.unwrap());
    assert!(ask(&world, waiting).await.last_at.is_some());
}

/// A change the server refused, or asked about, loses its words after that. Trying again reads the event, and then the user decides:
/// nothing waits in silence.
#[tokio::test]
async fn what_failed_and_lost_its_words_ends_when_it_is_tried_again() {
    let mut world = World::new(Kind::Apart).await;
    let large = "k".repeat(super::super::large::LARGE + 1);
    put(&world, page(vec![said("lunch", Some(&large), |_| {})], "1")).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, change("lunch", "dinner")).await;
    let waiting = only(&world).await.id;
    let store = world.store.clone();
    ask(&world, waiting).await;
    store
        .item_change_failed(waiting, "refused".to_owned())
        .await
        .unwrap();
    break_files(&world);
    store.open_event(event, None).await.unwrap();
    // What the server said stays what is shown.
    let state = only(&world).await;
    assert_eq!(state.problem.as_deref(), Some("refused"));
    read(&world, said("lunch", Some("2"), |_| {})).await;
    store.retry_item_change(waiting).await.unwrap();
    assert_eq!(store.items_to_ask(moment(9)).await.unwrap().len(), 1);
    let asked = store.ask_item_change(waiting, moment(9)).await.unwrap();
    assert_eq!(asked, None);
    let state = only(&world).await;
    assert_eq!(
        (state.state, state.problem.as_deref()),
        (ItemState::Failed, Some(KEPT_LOST))
    );
    assert_eq!(world.to_read().await, [event]);
    read(&world, said("lunch", Some("3"), |_| {})).await;
    let state = only(&world).await;
    assert_eq!(state.state, ItemState::Question);
    let kept = Some(Kept::new("3".to_owned()));
    let anew = store.replace_item_change(waiting, state.call, kept);
    assert!(anew.await.unwrap());
    assert!(ask(&world, waiting).await.last_at.is_some());
}

/// A question the server's answer led to stays that question when the file breaks.
#[tokio::test]
async fn a_question_keeps_its_reason_when_the_words_are_lost() {
    let mut world = World::new(Kind::Apart).await;
    let large = "k".repeat(super::super::large::LARGE + 1);
    put(&world, page(vec![said("lunch", Some(&large), |_| {})], "1")).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, change("lunch", "dinner")).await;
    let waiting = only(&world).await.id;
    ask(&world, waiting).await;
    let outcome = EventOutcome::ChangedElsewhere(vec![said("lunch", Some(&large), |event| {
        event.title = my_mail_model::Subject::new("supper");
    })]);
    end(&world, waiting, ItemOutcome::Event(outcome)).await;
    break_files(&world);
    world.store.open_event(event, None).await.unwrap();
    let state = only(&world).await;
    assert_eq!(
        (state.state, state.problem.as_deref()),
        (ItemState::Question, Some(CHANGED_ELSEWHERE))
    );
    let kept = Some(Kept::new("2".to_owned()));
    let anew = world.store.replace_item_change(waiting, state.call, kept);
    assert!(anew.await.unwrap());
    assert!(ask(&world, waiting).await.last_at.is_some());
}

/// A move that has begun and then failed: its words name the stage, so another plan is never put in their place.
#[tokio::test]
async fn a_begun_move_without_its_words_is_not_planned_anew() {
    let (mut world, name) = one_event(Kind::Files, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    let call = to_other(&mut world, &name);
    world.add(call, Some(event), None).await;
    let waiting = only(&world).await.id;
    let store = world.store.clone();
    ask(&world, waiting).await;
    let next = Kept::new("s".repeat(super::super::large::LARGE + 1));
    end(
        &world,
        waiting,
        ItemOutcome::Move(my_mail_model::MoveOutcome::GoesOn(next)),
    )
    .await;
    // The next stage was never asked for, the one before it was done.
    break_files(&world);
    let asked = store.ask_item_change(waiting, moment(9)).await.unwrap();
    assert_eq!(asked, None);
    let state = only(&world).await;
    assert_eq!(
        (state.state, state.problem.as_deref()),
        (ItemState::Failed, Some(KEPT_LOST))
    );
    assert_eq!(store.items_to_ask(moment(9)).await.unwrap(), []);
    let plan = Some(Kept::new("again".to_owned()));
    let anew = store.replace_item_change(waiting, state.call, plan.clone());
    assert!(anew.await.unwrap());
    let asked = ask(&world, waiting).await;
    assert!(asked.last_at.is_some(), "the copy may be there already");
    assert_eq!(asked.kept, plan);

    // It failed, and its words are lost before it is tried again.
    let failed = store.item_change_failed(waiting, "refused".to_owned());
    failed.await.unwrap();
    let forgotten = store.step(|db| db.run("DELETE FROM change_kept", []));
    assert_eq!(forgotten.await.unwrap(), 1);
    store.retry_item_change(waiting).await.unwrap();
    let due = store.items_to_ask(moment(99)).await.unwrap();
    assert_eq!(due.len(), 1);
    assert!(!due[0].has_to_be_planned);
    let asked = store.ask_item_change(waiting, moment(99)).await.unwrap();
    assert_eq!(asked, None);
    assert_eq!(only(&world).await.problem.as_deref(), Some(KEPT_LOST));
}

/// An event nothing is kept of is read again, and after some times without anything the user hears of it.
#[tokio::test]
async fn an_event_nothing_is_kept_of_is_read_again_and_not_for_ever() {
    let mut world = World::new(Kind::Apart).await;
    put(&world, page(vec![said("lunch", None, |_| {})], "1")).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, change("lunch", "dinner")).await;
    let waiting = only(&world).await.id;
    for time in 1..=MOST_TRIES {
        assert_eq!(only(&world).await.state, ItemState::Ready);
        for _ in 0..3 {
            // Until it was read, asking once more counts for nothing.
            let asked = world.store.ask_item_change(waiting, moment(9));
            assert_eq!(asked.await.unwrap(), None);
        }
        if time < MOST_TRIES {
            assert_eq!(world.to_read().await, [event]);
            // The server says it once more, and again nothing to keep.
            read(&world, said("lunch", None, |_| {})).await;
            world
                .store
                .step(|db| db.run("UPDATE events SET to_read = 0", []))
                .await
                .unwrap();
        }
    }
    let state = only(&world).await;
    assert_eq!(state.state, ItemState::Failed);
    assert_eq!(state.problem.as_deref(), Some(KEPT_LOST));
    // It was never asked, so trying again is just that.
    read(&world, said("lunch", Some("2"), |_| {})).await;
    world.store.retry_item_change(waiting).await.unwrap();
    let asked = ask(&world, waiting).await;
    assert_eq!(asked.last_at, None);
    assert_eq!(asked.kept.unwrap().as_str(), "2");
}

/// An outcome that says nothing to keep does not mean that the event is gone.
#[tokio::test]
async fn the_next_change_waits_for_what_is_kept_when_an_outcome_has_none() {
    let mut world = World::new(Kind::Apart).await;
    put(&world, page(vec![said("lunch", Some("1"), |_| {})], "1")).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, change("lunch", "dinner")).await;
    act(&mut world, 0, event, change("lunch", "supper")).await;
    let first = world.store.waiting_items().await.unwrap()[0].id;
    ask(&world, first).await;
    let outcome = EventOutcome::Done(EventSaved {
        news: vec![said("lunch", None, |_| {})],
        told: Told::Nobody,
        is_as_wished: true,
    });
    end(&world, first, ItemOutcome::Event(outcome)).await;
    let next = only(&world).await;
    assert_eq!((next.state, next.problem), (ItemState::Ready, None));
    read(&world, said("lunch", Some("2"), |_| {})).await;
    let asked = ask(&world, next.id).await;
    assert_eq!(asked.kept.unwrap().as_str(), "2");
}

/// When a country changes its clocks, series are counted again, and what takes place once is read again: its moments came with it.
#[tokio::test]
async fn other_zone_rules_have_everything_worked_out_again() {
    for kind in [Kind::Apart, Kind::Files, Kind::There] {
        let (world, _) = one_event(kind, "daily", 10, Some((1, 3))).await;
        let before = world.screen().await;
        let calendar = world.calendars[0];
        let same = window(-10, 80, true);
        let windows = world
            .store
            .put_calendar_window(calendar, same.clone(), moment(1));
        assert!(windows.await.unwrap()[0].cursor.is_some());
        assert_eq!(world.store.events_to_count(9).await.unwrap(), []);
        let other = WindowWish {
            rules: "2".to_owned(),
            ..same
        };
        for is_first in [true, false] {
            let windows = world
                .store
                .put_calendar_window(calendar, other.clone(), moment(2));
            assert_eq!(windows.await.unwrap()[0].cursor, None);
            let to_count = world.store.events_to_count(9).await.unwrap().len();
            assert_eq!(to_count, usize::from(kind != Kind::There));
            assert_eq!(world.screen().await, before, "it stays, first: {is_first}");
        }
    }
}

/// A file with this many occurrences that differ, the oldest first.
fn file(parts: i64, title: &str) -> Vec<EventNews> {
    let series = EventKind::Series(Repeats::OwnWay(vec!["RRULE:FREQ=HOURLY".to_owned()]));
    let stored = |event, kept: Option<&str>| {
        EventNews::Event(Box::new(StoredEvent {
            event,
            kept: kept.map(|kept| Kept::new(kept.to_owned())),
            kept_with: kept.is_none().then(|| id("file")),
        }))
    };
    let root = record(&id("file"), "hourly", 0, series);
    let mut news = vec![EventNews::Replaced(id("file")), stored(root, Some(title))];
    news.extend((0..parts).map(|hour| {
        let kind = EventKind::Occurrence {
            series: id("file"),
            key: key(hour),
            differs: true,
        };
        stored(record(&id("file"), title, hour, kind), None)
    }));
    news
}

async fn cursor(world: &World) -> Option<String> {
    let windows = world.store.calendar_windows(world.calendars[0]);
    windows.await.unwrap().remove(0).cursor
}

/// The hours of the events with this title.
async fn hours(store: &Store, title: &str) -> Vec<i64> {
    let view = store.calendar_view(span(-10, 200)).await.unwrap();
    view.rows
        .iter()
        .filter(|row| row.title.as_str() == title)
        .map(|row| match row.time {
            OccurrenceTime::Timed(from, _) => super::world::hour_of(from),
            OccurrenceTime::AllDay(..) => panic!("whole days"),
        })
        .collect()
}

/// Of a series with far too many that differ the latest are kept; the others are not shown at another time than theirs, and it is said.
#[tokio::test]
async fn a_series_keeps_so_many_that_differ_and_says_so() {
    let world = World::new(Kind::Files).await;
    let most = i64::try_from(MOST_PARTS).unwrap();
    put(&world, page(file(most, "one"), "1")).await;
    assert_eq!(hours(&world.store, "one").await.len(), MOST_PARTS);
    let view = world.store.calendar_view(span(0, 9)).await.unwrap();
    assert!(!view.is_cut_off, "that many are kept");

    put(&world, page(file(most + 150, "two"), "2")).await;
    assert_eq!(
        hours(&world.store, "two").await,
        (150..most + 150).collect::<Vec<_>>()
    );
    assert_eq!(hours(&world.store, "one").await, [0_i64; 0]);
    let view = world.store.calendar_view(span(0, 9)).await.unwrap();
    assert!(view.is_cut_off);
    let in_part = world.store.series_in_part().await.unwrap();
    assert_eq!(in_part.len(), 1);
    let left_out = MissingMeetings::Among(key(0), key(149));
    assert_eq!(in_part[0].missing, left_out);
    assert!(
        world
            .store
            .calendar_month(month())
            .await
            .unwrap()
            .is_cut_off
    );
    let to_count = world.store.events_to_count(9).await.unwrap().remove(0);
    let rows = (0..most + 200).map(at).collect();
    let counted = Counted {
        rows,
        is_cut_off: false,
        is_unknown: false,
    };
    let put_all = world
        .store
        .put_occurrences(to_count.event, to_count.revision, counted);
    assert!(put_all.await.unwrap());
    // Those left out are nowhere, the ones that differ once, and what nobody changed is the series.
    let rest: Vec<_> = (most + 150..most + 200).collect();
    assert_eq!(hours(&world.store, "hourly").await, rest);

    // One by one, as Google says them, it is the same: a later one takes the place of the oldest.
    let mut later = file(most + 151, "three")
        .pop()
        .into_iter()
        .collect::<Vec<_>>();
    later.extend(file(1, "early").pop());
    put(&world, page(later, "3")).await;
    assert_eq!(hours(&world.store, "three").await, [most + 150]);
    assert_eq!(hours(&world.store, "early").await, [0_i64; 0]);
    assert_eq!(
        hours(&world.store, "two").await,
        (151..most + 150).collect::<Vec<_>>()
    );

    // One there is no room for does not keep a later one of the same page out.
    let mut both = file(1, "early").pop().into_iter().collect::<Vec<_>>();
    both.extend(file(most + 152, "five").pop());
    put(&world, page(both, "3b")).await;
    assert_eq!(hours(&world.store, "five").await, [most + 151]);
    assert_eq!(hours(&world.store, "early").await, [0_i64; 0]);

    // With fewer in the file nothing is left out any more.
    put(&world, page(file(3, "four"), "4")).await;
    assert_eq!(hours(&world.store, "four").await, [0, 1, 2]);
    assert_eq!(world.store.series_in_part().await.unwrap(), []);
    let view = world.store.calendar_view(span(0, 9)).await.unwrap();
    assert!(!view.is_cut_off);
}

fn month() -> MonthSpan {
    MonthSpan {
        first: span(0, 1).first,
        begins: vec![moment(0)],
        until: moment(24),
        most: 3,
    }
}

fn at(hour: i64) -> OccurrenceRow {
    OccurrenceRow {
        key: key(hour),
        time: OccurrenceTime::Timed(moment(hour), moment(hour + 1)),
        said_by: None,
    }
}

/// A large page lets others in between its pieces. Cut off in the middle it takes nothing away, and is stored whole the next time.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_large_page_that_is_cut_off_is_read_once_more() {
    let world = Arc::new(World::new(Kind::Files).await);
    let mut before = file(700, "old");
    before.push(EventNews::LeftOut {
        series: id("file"),
        key: key(900),
    });
    put(&world, page(before, "1")).await;
    let next = |world: Arc<World>| async move { put(&world, page(file(800, "new"), "2")).await };
    let storing = tokio::spawn(next(Arc::clone(&world)));
    let mut seen_new = 0;
    while seen_new == 0 {
        // Nobody waits for the whole page: this reads on the connection that writes.
        assert_eq!(world.to_read().await, []);
        seen_new = hours(&world.store, "new").await.len();
    }
    storing.abort();
    let ended = storing.await;
    assert!(ended.is_err(), "it was stored before it could be cut off");
    let (old, new) = (
        hours(&world.store, "old").await.len(),
        hours(&world.store, "new").await.len(),
    );
    assert!(new < 800, "{new}");
    assert_eq!(
        old + new,
        700.max(new),
        "what was there stays until the end"
    );
    assert_eq!(cursor(&world).await.as_deref(), Some("1"));
    let left_out = |world: Arc<World>| async move {
        let count = world.store.call(|connection, path| {
            crate::db::Db::new(connection, path).count("SELECT count(*) FROM event_left_out", [])
        });
        count.await.unwrap()
    };
    assert_eq!(left_out(Arc::clone(&world)).await, 1);

    next(Arc::clone(&world)).await;
    assert_eq!(hours(&world.store, "new").await.len(), 800);
    assert_eq!(hours(&world.store, "old").await, [0_i64; 0]);
    assert_eq!(cursor(&world).await.as_deref(), Some("2"));
    assert_eq!(left_out(Arc::clone(&world)).await, 0);
}

/// Between the pieces of a page somebody else can write an event that page was about to take away: then it stays.
#[tokio::test]
async fn what_was_written_between_two_pieces_is_not_taken_away() {
    let world = World::new(Kind::Apart).await;
    let both = ["a", "b"].map(|name| said(name, Some("1"), |_| {}));
    put(&world, page(both.to_vec(), "1")).await;
    let events = [
        shown(&world, "a").await.event,
        shown(&world, "b").await.event,
    ];
    let calendar = world.calendars[0].raw();
    let old = world.store.step(move |db| {
        let mut old = super::super::news::Old::default();
        for event in events {
            old.add(db, event.raw())?;
        }
        Ok(old)
    });
    let old = old.await.unwrap();
    let newer = said("a", Some("2"), |event| {
        event.title = my_mail_model::Subject::new("newer");
    });
    read(&world, newer).await;
    let gone = world.store.step(move |db| {
        let mut touched = shown::Touched::default();
        old.go(db, calendar, &mut touched)?;
        shown::work_out(db, touched)
    });
    gone.await.unwrap();
    assert_eq!(world.screen().await, [(0, "newer".to_owned(), 10)]);
}

/// Counting that brings thousands is stored in pieces too, and what it does not name any more goes in pieces.
#[tokio::test]
async fn thousands_of_occurrences_are_stored_and_taken_away() {
    let world = World::new(Kind::Files).await;
    put(&world, page(file(2, "own"), "1")).await;
    for all in [0..1700_i64, 600..2000, 0..3] {
        let marked = world.store.step(|db| {
            db.run(
                "UPDATE events SET to_count = 1, revision = revision + 1 WHERE key = ''",
                [],
            )
        });
        marked.await.unwrap();
        let one = world.store.events_to_count(9).await.unwrap().remove(0);
        let counted = Counted {
            rows: all.clone().map(at).collect(),
            is_cut_off: false,
            is_unknown: false,
        };
        let late = world
            .store
            .put_occurrences(one.event, one.revision - 1, counted.clone());
        assert!(!late.await.unwrap());
        let put = world
            .store
            .put_occurrences(one.event, one.revision, counted);
        assert!(put.await.unwrap());
        let expected: Vec<_> = all.filter(|hour| *hour > 1).collect();
        assert_eq!(hours(&world.store, "hourly").await, expected);
        assert_eq!(world.store.events_to_count(9).await.unwrap(), []);
    }
}

/// A series nobody can count is on its first day at least, and the views name it.
#[tokio::test]
async fn a_series_that_cannot_be_counted_shows_its_first_day() {
    let unknown = Counted {
        rows: Vec::new(),
        is_cut_off: false,
        is_unknown: true,
    };
    let endless = Counted {
        is_cut_off: true,
        is_unknown: false,
        ..unknown.clone()
    };
    let strange = |set: fn(&mut EventRecord)| {
        said("strange", Some("1"), move |event| {
            event.kind = EventKind::Series(Repeats::OwnWay(vec!["RRULE:FREQ=ODD".to_owned()]));
            set(event);
        })
    };
    let on_an_unknown_clock = |event: &mut EventRecord| {
        let at = |hour| (LocalTime::in_utc(moment(hour)).unwrap(), Clock::Floating);
        event.time = EventTime::Timed {
            start: at(34),
            end: at(35),
        };
        event.moments = None;
    };
    let day = span(1, 2);
    let first = OccurrenceTime::Timed(moment(10), moment(11));
    for (counted, set, expected) in [
        (&unknown, (|_| {}) as fn(&mut EventRecord), first),
        (&endless, |_| {}, first),
        (
            &unknown,
            on_an_unknown_clock,
            OccurrenceTime::AllDay(day.first, day.end),
        ),
    ] {
        let world = World::new(Kind::Files).await;
        put(&world, page(vec![strange(set)], "1")).await;
        let one = world.store.events_to_count(9).await.unwrap().remove(0);
        let put = world
            .store
            .put_occurrences(one.event, one.revision, counted.clone());
        assert!(put.await.unwrap());
        let view = world.store.calendar_view(span(-10, 80)).await.unwrap();
        let times: Vec<_> = view.rows.iter().map(|row| row.time).collect();
        assert_eq!(times, [expected]);
        assert_eq!(view.first_day_only, [one.event]);
        assert!(!view.is_cut_off);
        let month = world.store.calendar_month(month()).await.unwrap();
        assert_eq!(month.first_day_only, [one.event]);
        // Once it can be counted, nothing of that is left.
        let news = said("strange", Some("2"), |event| {
            event.kind = EventKind::Series(Repeats::OwnWay(vec!["RRULE:FREQ=DAILY".to_owned()]));
        });
        self::put(&world, page(vec![news], "2")).await;
        let one = world.store.events_to_count(9).await.unwrap().remove(0);
        let counted = Counted {
            rows: vec![at(10), at(34)],
            is_cut_off: false,
            is_unknown: false,
        };
        let put = world
            .store
            .put_occurrences(one.event, one.revision, counted);
        assert!(put.await.unwrap());
        assert_eq!(hours(&world.store, "strange").await, [10, 34]);
        let view = world.store.calendar_view(span(-10, 80)).await.unwrap();
        assert_eq!(view.first_day_only, []);
    }
}

/// While an account is on its way out, nothing of it is on the screen, also not what was going to another account, and what was going
/// to it is where it was. When the user keeps the account after all, it is as before.
#[tokio::test]
async fn an_account_on_its_way_out_shows_nothing_from_the_first_moment() {
    let (mut world, name) = one_event(Kind::Files, "lunch", 10, None).await;
    let far = world.server.create(Item::new(2, "far", 20, None));
    world.sync().await;
    let (near_account, far_account) = (world.account, world.far);
    let event = shown(&world, "lunch").await.event;
    let ItemCall::Move(call) = to_other(&mut world, &name) else {
        panic!()
    };
    let out = ItemCall::Move(MoveCall {
        account: Some(far_account),
        to: id("far"),
        ..call.clone()
    });
    world.add(out, Some(event), None).await;
    let event = shown(&world, "far").await.event;
    let back = NewItemChange {
        account: far_account,
        call: ItemCall::Move(MoveCall {
            from: id("far"),
            event: id(&far),
            account: Some(near_account),
            to: id("main"),
            key: world.key(),
            ..call
        }),
        kept: Some(Kept::new("plan".to_owned())),
    };
    let added = world.store.add_item_changes(vec![back], None).await;
    assert!(matches!(added.unwrap(), ItemsAdded::Step(_)), "{event:?}");
    let both = [(0, "far".to_owned(), 20), (2, "lunch".to_owned(), 10)];
    assert_eq!(world.screen().await, both);
    let pending = |is| world.store.set_removal_pending(far_account, is);
    pending(true).await.unwrap();
    assert_eq!(world.screen().await, [(0, "lunch".to_owned(), 10)]);
    assert_eq!(world.store.items_to_ask(moment(99)).await.unwrap(), []);
    let found = world.store.search_events(looks_for("far", 0));
    assert_eq!(found.await.unwrap(), EventsFound::default());
    pending(false).await.unwrap();
    assert_eq!(world.screen().await, both);
    assert_eq!(world.store.items_to_ask(moment(99)).await.unwrap().len(), 2);
}

/// Of an account that is being removed no calendar is missing in a view, and nothing of it is said to be shown in part.
#[tokio::test]
async fn an_account_on_its_way_out_is_not_missed() {
    let mut world = World::new(Kind::Files).await;
    world.server.create(Item::new(2, "far", 20, Some((1, 3))));
    world.sync().await;
    let one = world.store.events_to_count(9).await.unwrap().remove(0);
    let counted = Counted {
        rows: vec![at(20), at(44)],
        is_cut_off: true,
        is_unknown: false,
    };
    let put = world
        .store
        .put_occurrences(one.event, one.revision, counted);
    assert!(put.await.unwrap());
    let far_away = span(0, 2000);
    let view = world.store.calendar_view(far_away).await.unwrap();
    assert!(view.is_cut_off && view.not_here.contains(&world.calendars[2]));
    let in_part = world.store.series_in_part().await.unwrap();
    let last = OccurrenceTime::Timed(moment(44), moment(45));
    let expected = SeriesInPart {
        event: one.event,
        title: my_mail_model::Subject::new("far"),
        missing: MissingMeetings::After(last),
    };
    assert_eq!(in_part, [expected]);
    world
        .store
        .set_removal_pending(world.far, true)
        .await
        .unwrap();
    let view = world.store.calendar_view(far_away).await.unwrap();
    assert_eq!(view.rows, []);
    assert!(!view.is_cut_off && !view.not_here.contains(&world.calendars[2]));
    assert_eq!(world.store.series_in_part().await.unwrap(), []);
}

/// A step can be undone for as long as it is held, and not when its time is over though nobody was asked yet, nor when something
/// later goes by it.
#[tokio::test]
async fn a_step_is_undone_only_while_it_is_held_and_nothing_goes_by_it() {
    let mut world = World::new(Kind::Apart).await;
    let held = |step| match step {
        ItemsAdded::Step(step) => step,
        other => panic!("{other:?}"),
    };
    let first = held(world.create_held(0, "new", 10, moment(50)).await);
    world.count().await;
    let row = shown(&world, "new").await;
    let open = world.store.open_event(row.event, None).await.unwrap();
    let name = open.unwrap().event.id;
    let call = world.event_call(0, change(name.as_str(), "newer"));
    let second = held(world.add(call, Some(row.event), Some(moment(50))).await);
    let undo = |step| world.store.undo_item_step(step);
    assert!(!undo(first).await.unwrap(), "the later one goes by it");
    assert_eq!(world.screen().await, [(0, "newer".to_owned(), 10)]);
    assert!(undo(second).await.unwrap());
    assert_eq!(world.screen().await, [(0, "new".to_owned(), 10)]);
    assert!(undo(first).await.unwrap());
    assert_eq!(world.screen().await, []);

    let ready = held(world.create(0, "ready", 10, None).await);
    assert_eq!(only(&world).await.state, ItemState::Ready);
    assert!(!world.store.undo_item_step(ready).await.unwrap());
    assert_eq!(only(&world).await.step, ready);
}

/// What waits for long is told of the calendars as well: from the moment the user did it, and not while it can be undone.
#[tokio::test]
async fn a_change_that_waits_for_long_is_known() {
    let mut world = World::new(Kind::Apart).await;
    let before = Timestamp::now();
    world.create_held(0, "held", 10, moment(50)).await;
    let waits = world.store.waiting_since(Timestamp::now()).await;
    assert_eq!(waits.unwrap(), []);
    world.create(0, "ready", 20, None).await;
    let now = Timestamp::now();
    let waits = world.store.waiting_since(now).await.unwrap();
    let [wait] = waits[..] else {
        panic!("one account has it: {waits:?}");
    };
    assert_eq!((wait.account, wait.changes), (world.account, 1));
    assert!(before <= wait.since && wait.since <= now);
    let earlier = Timestamp::from_unix_millis(before.unix_millis() - 1);
    let waits = world.store.waiting_since(earlier).await;
    assert_eq!(waits.unwrap(), [], "that is not long ago yet");
}

/// Guests would get an invitation and its cancellation right behind it.
#[tokio::test]
async fn an_event_that_is_deleted_before_any_server_heard_of_it_never_goes_out() {
    let step = |added| match added {
        ItemsAdded::Step(step) => step,
        other => panic!("{other:?}"),
    };
    let second = |second: i64| {
        my_mail_model::Timestamp::from_unix_millis(moment(50).unix_millis() + second * 1000)
    };
    let mut world = World::new(Kind::Apart).await;
    step(world.create_held(0, "new", 10, second(0)).await);
    world.count().await;
    let event = shown(&world, "new").await.event;
    let open = world.store.open_event(event, None).await.unwrap();
    let name = open.unwrap().event.id;
    let call = world.event_call(0, change(name.as_str(), "newer"));
    step(world.add(call, Some(event), Some(second(1))).await);
    let call = world.event_call(0, delete(name.as_str()));
    let deletion = step(world.add(call.clone(), Some(event), Some(second(5))).await);
    assert_eq!(world.screen().await, []);

    // While the deletion can be undone nothing goes out, though the time of the others is over.
    let store = world.store.clone();
    let turns = |at| {
        let store = store.clone();
        async move { store.items_to_ask(second(at)).await.unwrap() }
    };
    assert_eq!(turns(2).await, []);
    let waiting = store.waiting_items().await.unwrap();
    assert_eq!(waiting.len(), 3);
    let asked = store.ask_item_change(waiting[0].id, second(2)).await;
    assert_eq!(asked.unwrap(), None);
    // Undone, the event goes its way again.
    assert!(store.undo_item_step(deletion).await.unwrap());
    let turn = turns(2).await;
    assert_eq!(turn.len(), 1);
    assert_eq!(turn[0].id, waiting[0].id);

    // Deleted for good: all of it is gone, and nothing was asked.
    step(world.add(call, Some(event), Some(second(5))).await);
    assert_eq!(turns(6).await, []);
    assert_eq!(store.waiting_items().await.unwrap(), []);
    assert_eq!(world.screen().await, []);
    world.check().await;
}

/// Once a server was asked for it somebody may know of the event: then the deletion goes out.
#[tokio::test]
async fn an_event_that_may_be_at_the_server_is_deleted_there() {
    let mut world = World::new(Kind::Apart).await;
    world.create(0, "new", 10, None).await;
    world.count().await;
    let event = shown(&world, "new").await.event;
    let open = world.store.open_event(event, None).await.unwrap();
    let name = open.unwrap().event.id;
    let made = only(&world).await.id;
    let asked = world.store.ask_item_change(made, moment(1)).await.unwrap();
    assert!(asked.is_some());
    let call = world.event_call(0, delete(name.as_str()));
    let added = world.add(call, Some(event), None).await;
    assert!(matches!(added, ItemsAdded::Step(_)));
    // my-mail ended meanwhile: nobody knows whether the event was made.
    let store = &world.store;
    store.item_changes_after_start(world.account).await.unwrap();
    let turn = store.items_to_ask(moment(2)).await.unwrap();
    let ids: Vec<_> = turn.iter().map(|item| (item.id, item.is_open)).collect();
    assert_eq!(ids, [(made, true)]);
    assert_eq!(store.waiting_items().await.unwrap().len(), 2);
}

/// The occurrence a series ends before is the first that is gone: the one before it stays, also when one of them says something of
/// its own.
#[tokio::test]
async fn a_series_ends_just_before_the_occurrence_that_was_named() {
    for own in [None, Some(10 + 24), Some(10 + 48)] {
        let mut world = World::new(Kind::Files).await;
        let mut item = Item::new(0, "daily", 10, Some((1, 5)));
        if let Some(own) = own {
            item.own.insert(own, Some(("daily".to_owned(), own + 1)));
        }
        let name = world.server.create(item);
        world.sync().await;
        world.count().await;
        let event = shown(&world, "daily").await.event;
        let ending = EventWork::End {
            seen: EventSeen {
                occurrence: Some(key(10 + 48)),
                ..seen(&name)
            },
        };
        act(&mut world, 0, event, ending).await;
        // Before the counting has caught up, and after it.
        let second = 10 + 24 + i64::from(own == Some(10 + 24));
        for _ in 0..2 {
            let expected = [10, second].map(|at| (0, "daily".to_owned(), at));
            assert_eq!(world.screen().await, expected, "{own:?}");
            world.count().await;
        }
        assert!(world.ask(0, Fate::Fine).await);
        world.count().await;
        assert_eq!(world.screen().await.len(), 2, "{own:?}");
    }
}

/// A day draws as many as there is room for, and counts all.
#[tokio::test]
async fn a_month_draws_no_more_than_there_is_room_for() {
    let world = World::new(Kind::Apart).await;
    let news = ["a", "b", "c", "d", "e"].map(|name| said(name, Some("1"), |_| {}));
    put(&world, page(news.to_vec(), "1")).await;
    let month = world.store.calendar_month(month()).await.unwrap();
    assert_eq!((month.days[0].all, month.days[0].shown.len()), (5, 3));
    assert_eq!(month.rows.len(), 3, "nothing is read that is not drawn");
}

/// A window speaks only for what lies in it: occurrences of another one are what our change made of them until that one has read.
#[tokio::test]
async fn a_window_does_not_speak_for_occurrences_it_does_not_have() {
    let mut world = World::with_windows(Kind::There, true).await;
    world.create(0, "daily", 10, Some((1, 12))).await;
    assert!(world.ask(0, Fate::Fine).await);
    for _ in 0..2 {
        world.sync().await;
        world.count().await;
    }
    let name = world.server.items.keys().next().unwrap().clone();
    let event = shown(&world, "daily").await.event;
    act(&mut world, 0, event, change(&name, "newer")).await;
    assert!(world.ask(0, Fate::Fine).await);
    world.count().await;
    let expected = world.server_screen();
    assert_eq!(expected.len(), 12);
    assert_eq!(world.screen().await, expected);
    for which in [0, 0, 0, 1, 1] {
        while world.page(0, which, 7).await {}
        world.count().await;
        assert_eq!(world.screen().await, expected, "after window {which}");
    }
}

/// What a request was made with stays, whatever becomes of the event meanwhile: the server knows it by the same words.
#[tokio::test]
async fn a_request_that_is_out_keeps_what_it_was_made_with() {
    let mut world = World::new(Kind::Apart).await;
    put(&world, page(vec![said("lunch", Some("1"), |_| {})], "1")).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, change("lunch", "dinner")).await;
    act(&mut world, 0, event, change("lunch", "supper")).await;
    let waiting = world.store.waiting_items().await.unwrap();
    let (first, second) = (waiting[0].id, waiting[1].id);
    ask(&world, first).await;
    // Two that turned out to be about one event: both are out.
    let begun = world.store.step(move |db| {
        db.run(
            "UPDATE item_changes SET began = 1 WHERE id = ?1",
            [second.raw()],
        )?;
        db.run(
            "INSERT INTO handed_out (account_id, name, kind, key, change_id, plan, stage, at) \
             SELECT account_id, 'id:lunch', 'invited', '', id, 0, 0, 5 FROM item_changes WHERE id = ?1",
            [second.raw()],
        )?;
        db.run(
            "DELETE FROM change_kept WHERE change_id = ?1",
            [second.raw()],
        )?;
        db.run(
            "INSERT INTO change_kept (change_id, text) VALUES (?1, 'sent')",
            [second.raw()],
        )
    });
    begun.await.unwrap();
    let outcome = EventOutcome::Done(EventSaved {
        news: vec![said("lunch", Some("2"), |_| {})],
        told: Told::Nobody,
        is_as_wished: true,
    });
    end(&world, first, ItemOutcome::Event(outcome)).await;
    let asked = ask(&world, second).await;
    assert_eq!(asked.kept.unwrap().as_str(), "sent");
    assert_eq!(
        asked.last_at.map(my_mail_model::Timestamp::unix_millis),
        Some(5)
    );
}

// What the core asked for.

/// A reminder that was put off or is done counts for the time that was shown, and comes anew when the event is moved.
#[tokio::test]
async fn a_reminder_is_done_for_the_time_it_was_marked_for() {
    let (mut world, name) = one_event(Kind::Apart, "daily", 10, Some((1, 3))).await;
    let event = shown(&world, "daily").await.event;
    let mark = |hour, snoozed_until| ReminderMark {
        event,
        key: Some(key(hour)),
        minutes: 15,
        snoozed_until,
    };
    let time = |hour| OccurrenceTime::Timed(moment(hour), moment(hour + 1));
    let store = world.store.clone();
    let put = |mark, time| store.mark_reminder(mark, time);
    let marks = || store.reminder_marks();
    let (first, second) = (mark(10, Some(moment(9))), mark(34, None));
    put(first, time(10)).await.unwrap();
    put(second, time(34)).await.unwrap();
    assert_eq!(marks().await.unwrap(), [first, second]);
    let done = ReminderMark {
        minutes: 5,
        ..mark(10, None)
    };
    put(done, time(10)).await.unwrap();
    assert_eq!(marks().await.unwrap(), [done, second]);
    // What was shown is not there any more, or never was.
    put(first, time(12)).await.unwrap();
    put(mark(11, None), time(11)).await.unwrap();
    assert_eq!(marks().await.unwrap(), [done, second]);

    // One gets words of its own and stays where it is: what was done stays done, under the name it has now.
    let named = EventWork::Change {
        seen: EventSeen {
            occurrence: Some(key(34)),
            ..seen(&name)
        },
        wish: Box::new(my_mail_model::EventWish {
            title: Some("other".to_owned()),
            ..my_mail_model::EventWish::default()
        }),
        loses: Box::default(),
    };
    act(&mut world, 0, event, named).await;
    let row = shown(&world, "other").await;
    assert_ne!(row.event, event);
    let second = ReminderMark {
        event: row.event,
        ..second
    };
    assert_eq!(marks().await.unwrap(), [done, second]);
    put(second, row.time).await.unwrap();
    assert_eq!(marks().await.unwrap(), [done, second]);

    // One is moved: only that one is reminded of again.
    let moved = EventWork::Change {
        seen: EventSeen {
            occurrence: Some(key(10)),
            ..seen(&name)
        },
        wish: Box::new(my_mail_model::EventWish {
            time: Some(super::world::time(12)),
            ..my_mail_model::EventWish::default()
        }),
        loses: Box::default(),
    };
    let ItemsAdded::Step(step) = ({
        let call = world.event_call(0, moved);
        world.add(call, Some(event), Some(moment(50))).await
    }) else {
        panic!()
    };
    world.count().await;
    assert_eq!(marks().await.unwrap(), [second]);
    // Taken back, it is where it was marked.
    assert!(world.store.undo_item_step(step).await.unwrap());
    world.count().await;
    assert_eq!(marks().await.unwrap(), [done, second]);
}

/// What is ahead has every reminder of an event, and an event far ahead whose reminder comes sooner.
#[tokio::test]
async fn what_is_ahead_has_each_reminder_and_those_from_afar() {
    use my_mail_model::{Reminder, ReminderAt, Reminders};
    let mut world = World::new(Kind::Apart).await;
    let reminds = |minutes: &[i32]| {
        let one = |minutes: &i32| Reminder {
            at: ReminderAt::BeforeStart(*minutes),
            by_mail: false,
        };
        Reminders::Own(minutes.iter().map(one).collect())
    };
    let timed = |hour: i64, minutes: &[i32]| {
        let reminders = reminds(minutes);
        move |event: &mut EventRecord| {
            event.time = super::world::time(hour);
            event.moments = Some((moment(hour), moment(hour + 1)));
            event.reminders = reminders;
        }
    };
    let whole_day = |number: i64, days: i64, minutes: &[i32]| {
        let reminders = reminds(minutes);
        move |event: &mut EventRecord| {
            event.time = EventTime::AllDay {
                first: span(number, number + 1).first,
                until: span(number + days, number + days + 1).first,
            };
            event.moments = None;
            event.reminders = reminders;
        }
    };
    let day = 24 * 60;
    let long = |event: &mut EventRecord| {
        event.time = EventTime::Timed {
            start: (LocalTime::in_utc(moment(20 * 24)).unwrap(), Clock::Utc),
            end: (LocalTime::in_utc(moment(30 * 24)).unwrap(), Clock::Utc),
        };
        event.moments = Some((moment(20 * 24), moment(30 * 24)));
        event.reminders = reminds(&[10 * day + 1]);
    };
    // The span ends with day 10.
    let news = vec![
        said("near", Some("1"), timed(30, &[5, 60, -5, 60])),
        said("none", Some("1"), timed(31, &[])),
        said("soon", Some("1"), timed(20 * 24, &[10 * day + 1, 5])),
        said("late", Some("1"), timed(20 * 24, &[10 * day])),
        said("festival", Some("1"), long),
        said("trip", Some("1"), whole_day(12, 1, &[2 * day + 1])),
        said("fair", Some("1"), whole_day(12, 1, &[2 * day])),
        said("cruise", Some("1"), whole_day(13, 9, &[3 * day + 1, day])),
    ];
    put(&world, page(news, "1")).await;
    world.count().await;
    let ahead = world.store.events_ahead(span(0, 10)).await.unwrap();
    let mut found: Vec<_> = ahead
        .view
        .rows
        .iter()
        .map(|row| {
            (
                row.title.as_str(),
                ahead.names[&row.event].reminders.clone(),
            )
        })
        .collect();
    found.sort();
    let day = 24 * 60;
    let expected = [
        ("cruise", vec![3 * day + 1, day]),
        ("festival", vec![10 * day + 1]),
        ("near", vec![60, 5]),
        ("none", vec![]),
        ("soon", vec![10 * day + 1, 5]),
        ("trip", vec![2 * day + 1]),
    ];
    assert_eq!(found, expected);
    // A calendar's usual ones, where the event has none of its own.
    let calendar = CalendarRecord {
        usual_reminders: vec![Reminder {
            at: ReminderAt::BeforeStart(25),
            by_mail: false,
        }],
        ..super::world::calendar_record("main", true)
    };
    let all = vec![calendar, super::world::calendar_record("other", false)];
    let put_all = world.store.put_calendars(world.account, all, 0, moment(1));
    put_all.await.unwrap();
    let usual = |event: &mut EventRecord| event.reminders = Reminders::Usual;
    put(&world, page(vec![said("usual", Some("1"), usual)], "2")).await;
    let ahead = world.store.events_ahead(span(0, 10)).await.unwrap();
    let rows = &ahead.view.rows;
    let row = rows.iter().find(|row| row.title.as_str() == "usual");
    assert_eq!(ahead.names[&row.unwrap().event].reminders, [25]);
}

/// Marks of more than a year ago go, whether of whole days or of hours; one put off until later stays.
#[tokio::test]
async fn old_marks_are_tidied_away() {
    let mut world = World::new(Kind::Apart).await;
    let day = |number| span(number, number + 1).first;
    let all_day = |event: &mut EventRecord| {
        event.time = EventTime::AllDay {
            first: day(1),
            until: day(2),
        };
        event.moments = None;
    };
    let far = 24 * 402;
    let late = move |event: &mut EventRecord| {
        event.time = super::world::time(far);
        event.moments = Some((moment(far), moment(far + 1)));
    };
    let news = vec![
        said("hour", Some("1"), |_| {}),
        said("asleep", Some("1"), |_| {}),
        said("day", Some("1"), all_day),
        said("late", Some("1"), late),
    ];
    put(&world, page(news, "1")).await;
    let wide = window(-10, 500, true);
    let put_wide = world
        .store
        .put_calendar_window(world.calendars[0], wide, moment(1));
    put_wide.await.unwrap();
    world.count().await;
    for (title, until) in [
        ("hour", None),
        ("asleep", Some(moment(far))),
        ("day", None),
        ("late", None),
    ] {
        let view = world.store.calendar_view(span(-10, 490)).await.unwrap();
        let row = view.rows.iter().find(|row| row.title.as_str() == title);
        let row = row.unwrap();
        let mark = ReminderMark {
            event: row.event,
            key: row.key,
            minutes: 0,
            snoozed_until: until,
        };
        world.store.mark_reminder(mark, row.time).await.unwrap();
        let marks = world.store.reminder_marks().await.unwrap().len();
        assert_eq!(marks, if title == "late" { 2 } else { marks }, "{title}");
        assert!(title != "day" || marks == 3);
    }
}

/// "Always do this" is kept for one account, until the user says otherwise.
#[tokio::test]
async fn who_tells_people_is_chosen_for_each_account() {
    use my_mail_model::TellingChoice::{ByMail, Nobody};
    let mut world = World::new(Kind::Files).await;
    assert_eq!(world.store.telling_choices().await.unwrap(), []);
    let set = async |world: &World, account, choice| {
        let set = world.store.set_telling_choice(account, choice);
        set.await.unwrap();
    };
    set(&world, world.account, Some(ByMail)).await;
    set(&world, world.far, Some(Nobody)).await;
    world.restart().await;
    let both = [(world.account, ByMail), (world.far, Nobody)];
    assert_eq!(world.store.telling_choices().await.unwrap(), both);
    set(&world, world.account, None).await;
    assert_eq!(world.store.telling_choices().await.unwrap(), both[1..]);
    world.remove_far().await;
    assert_eq!(world.store.telling_choices().await.unwrap(), []);
    let gone = world.store.set_telling_choice(world.far, Some(ByMail));
    let error = gone.await.unwrap_err();
    assert!(matches!(error, crate::StoreError::NotFound { id } if id == world.far));
}

/// The same id can be in two accounts, and each server is asked in its own way: whatever has to be done says whose it is.
#[tokio::test]
async fn whatever_is_to_be_done_says_in_which_account() {
    let mut world = World::new(Kind::Files).await;
    let near = world.server.create(Item::new(0, "near", 10, Some((1, 3))));
    world.server.create(Item::new(2, "far", 20, Some((1, 3))));
    world.sync().await;
    let to_count = world.store.events_to_count(9).await.unwrap();
    let mut whose: Vec<_> = to_count
        .iter()
        .map(|one| (one.account == world.far, one.calendar))
        .collect();
    whose.sort_unstable();
    let expected = [(false, world.calendars[0]), (true, world.calendars[2])];
    assert_eq!(whose, expected);
    world.count().await;
    // On its way to the other account it is still what its own server said.
    let event = shown(&world, "near").await.event;
    let ItemCall::Move(call) = to_other(&mut world, &near) else {
        panic!()
    };
    let call = ItemCall::Move(MoveCall {
        account: Some(world.far),
        to: id("far"),
        ..call
    });
    world.add(call, Some(event), None).await;
    assert_eq!(shown(&world, "near").await.calendar, world.calendars[2]);
    let asked = world
        .store
        .items_to_ask(moment(99))
        .await
        .unwrap()
        .remove(0);
    assert_eq!(asked.account, world.account);
    assert_eq!(asked.calendar, Some(world.calendars[0]));
    let marked = world.store.step(move |db| {
        let id = event.raw();
        db.run(
            "UPDATE events SET to_count = 1, revision = revision + 1 WHERE id = ?1",
            [id],
        )
    });
    marked.await.unwrap();
    let one = world.store.events_to_count(9).await.unwrap().remove(0);
    assert_eq!(
        (one.account, one.calendar),
        (world.account, world.calendars[0])
    );
}

/// The text the user saw is broken before their change was asked for, and the event is another one meanwhile: nothing is written over somebody
/// else's change, the user is asked. With the same text there again, it goes on.
#[tokio::test]
async fn a_change_without_what_was_seen_is_a_question() {
    for is_same in [false, true] {
        let mut world = World::new(Kind::Apart).await;
        let large = "k".repeat(super::super::large::LARGE + 1);
        put(&world, page(vec![said("lunch", Some(&large), |_| {})], "1")).await;
        let event = shown(&world, "lunch").await.event;
        act(&mut world, 0, event, change("lunch", "dinner")).await;
        let waiting = only(&world).await;
        break_files(&world);
        let store = world.store.clone();
        let asked = store.ask_item_change(waiting.id, moment(9)).await.unwrap();
        assert_eq!(asked, None);
        assert_eq!(world.to_read().await, [event]);
        let news = if is_same {
            said("lunch", Some(&large), |_| {})
        } else {
            said("lunch", Some("2"), |event| {
                event.title = my_mail_model::Subject::new("supper");
            })
        };
        read(&world, news).await;
        let state = only(&world).await;
        if is_same {
            assert_eq!(state.state, ItemState::Ready);
            assert_eq!(ask(&world, waiting.id).await.kept.unwrap().as_str(), large);
            continue;
        }
        assert_eq!(
            (state.state, state.problem.as_deref()),
            (ItemState::Question, Some(CHANGED_ELSEWHERE))
        );
        assert_eq!(store.items_to_ask(moment(99)).await.unwrap(), []);
        let anew = store.replace_item_change(waiting.id, waiting.call, None);
        assert!(anew.await.unwrap());
        assert_eq!(ask(&world, waiting.id).await.kept.unwrap().as_str(), "2");
    }
}
