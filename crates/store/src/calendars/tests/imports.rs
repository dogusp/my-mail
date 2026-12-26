//! Events that come in from a file: each is a waiting change like the user's own, and what becomes of it is written down with it.

use my_mail_model::{
    CalendarCall, CalendarOutcome, CalendarWork, EventDraft, EventNews, EventOutcome, EventSeen,
    EventWish, EventWork, FolderName, Kept, MoveCall, RemoteId, Timestamp,
};

use super::super::*;
use super::cases::{ask, calendar_work, change, delete, end, only, shown, to_other};
use super::world::{Fate, Item, Kind, World, calendar_record, id, key, moment, rule, saved, time};
use crate::{
    FileText, ImportId, ImportKind, ImportPlan, ImportResult, ImportShelf, ImportState, ImportSums,
    ImportThing, LossAbout, LossToAdd, MadeThing, TargetState, ThingSent, ThingStep,
};

fn text(text: &str) -> FileText {
    FileText::new(text.to_owned())
}

fn loss(thing: Option<i64>, what: &str) -> LossToAdd {
    LossToAdd {
        item: None,
        folder: None,
        date: Some(moment(3)),
        what: what.to_owned(),
        name: None,
        count: Some(1),
        size: None,
        is_loss: true,
        about: Some(LossAbout {
            thing,
            shelf: 1,
            title: Some(text("Regatta")),
        }),
    }
}

async fn set(world: &World, import: ImportId, state: ImportState) {
    let set = world.store.set_import_state(import, state, None, moment(1));
    assert!(set.await.unwrap());
}

/// An import of `count` events in calendar 1 that runs, and one in calendar 2 that nobody wants.
async fn begun(world: &World, count: u64) -> ImportId {
    let store = &world.store;
    let import = store.new_import(ImportKind::Mail, text("club.ics"), moment(1));
    let import = import.await.unwrap();
    for shelf in [1, 2] {
        let found = ImportShelf {
            shelf,
            kind: ImportKind::Calendar,
            name: FolderName::new("Club"),
            is_wanted: false,
        };
        assert!(store.add_import_shelf(import, found).await.unwrap());
    }
    let places = (0..count).collect();
    assert!(store.add_import_things(import, 1, places).await.unwrap());
    assert!(store.add_import_things(import, 2, vec![0]).await.unwrap());
    let plan = ImportPlan {
        account: world.account,
        record: text("{}"),
        target_folder: None,
        new_name: None,
        folders: Vec::new(),
        shelves: vec![1],
        things_name: Some(text("Imported")),
        losses: Vec::new(),
    };
    assert!(store.begin_import(import, plan).await.unwrap());
    // Too late.
    assert!(!store.add_import_things(import, 1, vec![9]).await.unwrap());
    set(world, import, ImportState::Running).await;
    import
}

fn change_of(world: &World, call: ItemCall, kept: Option<Kept>) -> NewItemChange {
    NewItemChange {
        account: world.account,
        call,
        kept,
    }
}

fn makes(world: &mut World, title: &str) -> NewItemChange {
    let key = world.key();
    let draft = EventDraft {
        time: time(3),
        says: EventWish {
            title: Some(title.to_owned()),
            ..EventWish::default()
        },
    };
    let draft = Box::new(draft);
    let call = world.event_call(0, EventWork::Create { key, draft });
    change_of(world, call, None)
}

fn step(thing: i64, (step, steps): (u32, u32), change: NewItemChange) -> ThingStep {
    ThingStep {
        thing,
        step,
        steps,
        part: 0,
        change,
        lost: Vec::new(),
    }
}

async fn send(world: &World, import: ImportId, step: ThingStep) -> ThingSent {
    world.store.send_import_thing(import, step).await.unwrap()
}

async fn sums(world: &World, import: ImportId) -> ImportSums {
    world.store.import_targets(import).await.unwrap()[0].sums
}

async fn words(world: &World, import: ImportId) -> Vec<String> {
    let losses = world.store.import_losses(import, 0, 100).await.unwrap();
    losses.into_iter().map(|row| row.loss.what).collect()
}

async fn waiting(world: &World, import: ImportId) -> Vec<ImportThing> {
    let things = world
        .store
        .waiting_import_things(import, ImportKind::Calendar, 100);
    things.await.unwrap()
}

/// An event that came in.
async fn one_in(world: &mut World) -> (ImportId, MadeThing) {
    let import = begun(world, 1).await;
    let made = makes(world, "Regatta");
    assert_eq!(
        send(world, import, step(1, (0, 1), made)).await,
        ThingSent::Go
    );
    assert!(world.ask(0, Fate::Fine).await);
    let mut there = world
        .store
        .import_things_to_remove(import, 10)
        .await
        .unwrap();
    assert_eq!(there.len(), 1);
    (import, there.remove(0))
}

/// Every end of a making, and what is told of it. An answer that was lost is asked for again, and makes nothing twice.
#[tokio::test]
async fn an_event_is_in_once_its_server_has_it() {
    for kind in [Kind::There, Kind::Apart, Kind::Files] {
        for fate in [
            Fate::Fine,
            Fate::LostAnswer,
            Fate::LostRequest,
            Fate::Refused,
        ] {
            let mut world = World::new(kind).await;
            let import = begun(&world, 2).await;
            assert_eq!(waiting(&world, import).await.len(), 2);
            let mut first = step(1, (0, 1), makes(&mut world, "Regatta"));
            first.lost = vec![loss(Some(1), "file")];
            assert_eq!(send(&world, import, first.clone()).await, ThingSent::Go);
            // Once.
            assert_eq!(send(&world, import, first).await, ThingSent::NotNow);
            assert_eq!(waiting(&world, import).await.len(), 1);
            assert!(world.store.waiting_items().await.unwrap()[0].is_import);
            // The import says itself how far it is.
            let waits = world.store.waiting_since(Timestamp::now()).await;
            assert_eq!(waits.unwrap(), []);
            world.ask(0, fate).await;
            while world.ask(0, Fate::Fine).await {}
            world.store.settle_import_things(import).await.unwrap();
            assert_eq!(world.store.import_calls(import).await.unwrap(), 0);
            assert_eq!(world.store.waiting_items().await.unwrap(), []);
            let is_refused = fate == Fate::Refused;
            let sums = sums(&world, import).await;
            assert_eq!(
                (sums.there, sums.failed, sums.waiting, sums.asked),
                (u64::from(!is_refused), u64::from(is_refused), 1, 0),
                "{kind:?} {fate:?}"
            );
            // That it is not in is all there is to say.
            let expected = if is_refused { "refused" } else { "file" };
            let losses = world.store.import_losses(import, 0, 9).await.unwrap();
            assert_eq!(losses.len(), 1);
            assert_eq!(losses[0].loss, loss(Some(1), expected));
            assert_eq!(world.server.items.len(), usize::from(!is_refused));
            world.sync().await;
            assert_eq!(world.screen().await, world.server_screen());
        }
    }
}

/// A series of a file with a time that was called off and one that was moved: a change each, one after the other.
#[tokio::test]
async fn a_series_comes_in_by_steps() {
    for kind in [Kind::There, Kind::Apart, Kind::Files] {
        let mut world = World::new(kind).await;
        let import = begun(&world, 1).await;
        let mut made = makes(&mut world, "Rowing");
        if let ItemCall::Event(call) = &mut made.call
            && let EventWork::Create { draft, .. } = &mut call.work
        {
            draft.says.repeats = Some(Some(rule(1, 4)));
        }
        assert_eq!(
            send(&world, import, step(1, (0, 4), made)).await,
            ThingSent::Go
        );
        assert_eq!(waiting(&world, import).await, []);
        for (expected, hour, is_off, fate) in [
            (1, 27, true, Fate::Fine),
            (2, 51, false, Fate::Fine),
            // What can't be done is told, and the event is in.
            (3, 75, true, Fate::Refused),
        ] {
            while world.ask(0, Fate::Fine).await {}
            let thing = waiting(&world, import).await[0];
            assert_eq!(thing.step, expected);
            // It goes on after a restart, too.
            world.restart().await;
            let part = world.store.import_part(import, 1, 0).await.unwrap();
            let (name, _) = part.unwrap();
            let seen = EventSeen {
                id: name,
                occurrence: Some(key(hour)),
            };
            let work = if is_off {
                EventWork::Delete {
                    seen,
                    note: String::new(),
                }
            } else {
                let mut work = change("x", "Other");
                if let EventWork::Change { seen: own, .. } = &mut work {
                    *own = seen;
                }
                work
            };
            let call = world.event_call(0, work);
            let kept = None;
            let next = step(1, (expected, 4), change_of(&world, call, kept));
            assert_eq!(send(&world, import, next).await, ThingSent::Go, "{kind:?}");
            assert!(world.ask(0, fate).await);
            while world.ask(0, Fate::Fine).await {}
            world.store.settle_import_things(import).await.unwrap();
        }
        let sums = sums(&world, import).await;
        assert_eq!((sums.there, sums.waiting), (1, 0), "{kind:?}");
        assert_eq!(words(&world, import).await, ["something"]);
        let own = &world.server.items.values().next().unwrap().own;
        assert_eq!(own.len(), 2);
        assert!(own[&27].is_none() && own[&51].is_some());

        // The later steps were ours as well: nobody else changed it.
        finish(&world, import).await;
        set(&world, import, ImportState::Removing).await;
        let made = world
            .store
            .import_things_to_remove(import, 9)
            .await
            .unwrap()
            .remove(0);
        let name = made.remote_id.clone().unwrap();
        let call = world.event_call(0, delete(name.as_str()));
        let change = change_of(&world, call, made.kept.clone());
        let remove = world.store.remove_import_thing(import, made, Some(change));
        remove.await.unwrap();
        while world.ask(0, Fate::Fine).await {}
        world.store.settle_import_things(import).await.unwrap();
        assert!(world.server.items.is_empty(), "{kind:?}");
    }
}

/// Taking it out goes by what the server gave when it came in: what was changed since stays.
#[tokio::test]
async fn what_somebody_changed_stays() {
    for kind in [Kind::There, Kind::Apart, Kind::Files] {
        for (is_changed, is_gone) in [(false, false), (true, false), (false, true)] {
            let mut world = World::new(kind).await;
            let (import, made) = one_in(&mut world).await;
            let name = made.remote_id.clone().unwrap();
            assert!(made.kept.is_some());
            if is_changed {
                world.server.change(name.as_str(), |item: &mut Item| {
                    "Mine".clone_into(&mut item.title);
                });
            }
            if is_gone {
                world.server.delete(name.as_str());
                world.sync().await;
            }
            finish(&world, import).await;
            set(&world, import, ImportState::Removing).await;
            let call = world.event_call(0, delete(name.as_str()));
            let change = change_of(&world, call, made.kept.clone());
            let store = world.store.clone();
            let remove = store.remove_import_thing(import, made, Some(change));
            remove.await.unwrap();
            while world.ask(0, Fate::Fine).await {}
            store.settle_import_things(import).await.unwrap();
            assert_eq!(store.import_calls(import).await.unwrap(), 0);
            assert_eq!(store.waiting_items().await.unwrap(), []);
            let sums = sums(&world, import).await;
            let expected = (u64::from(!is_changed), u64::from(is_changed));
            assert_eq!((sums.removed, sums.changed), expected, "{kind:?} {is_gone}");
            assert_eq!(sums.there, sums.changed);
            assert_eq!(world.server.items.len(), usize::from(is_changed));
            let left = store.import_things_to_remove(import, 9).await.unwrap();
            assert_eq!(left, []);
        }
    }
}

/// Takes out all that came in, with what is known of each.
async fn take_out(world: &mut World, import: ImportId) -> ImportSums {
    let made = world.store.import_things_to_remove(import, 9).await;
    for made in made.unwrap() {
        let name = made.remote_id.clone().unwrap();
        let call = world.event_call(0, delete(name.as_str()));
        let change = change_of(world, call, made.kept.clone());
        let remove = world.store.remove_import_thing(import, made, Some(change));
        remove.await.unwrap();
    }
    while world.ask(0, Fate::Fine).await {}
    world.store.settle_import_things(import).await.unwrap();
    assert_eq!(world.store.import_calls(import).await.unwrap(), 0);
    sums(world, import).await
}

/// The answer to an event was lost, and somebody changed the event before my-mail asked again: what is found then is not what it wrote.
#[tokio::test]
async fn what_was_changed_before_its_answer_came_stays() {
    for kind in [Kind::There, Kind::Apart, Kind::Files] {
        let mut world = World::new(kind).await;
        let import = begun(&world, 1).await;
        let made = makes(&mut world, "Regatta");
        send(&world, import, step(1, (0, 1), made)).await;
        assert!(world.ask(0, Fate::LostAnswer).await);
        let name = world.server.items.keys().next().unwrap().clone();
        world.server.change(&name, |item: &mut Item| {
            "Mine".clone_into(&mut item.title);
        });
        world.restart().await;
        while world.ask(0, Fate::Fine).await {}
        world.store.settle_import_things(import).await.unwrap();
        assert_eq!(sums(&world, import).await.there, 1);
        // The list brings it as it is now, and that says nothing either.
        world.sync().await;
        finish(&world, import).await;
        set(&world, import, ImportState::Removing).await;
        let sums = take_out(&mut world, import).await;
        assert_eq!((sums.there, sums.unnamed, sums.removed), (1, 1, 0));
        assert_eq!(world.server.items[&name].title, "Mine", "{kind:?}");
    }
}

/// Somebody changes a series while one of its times still waits, at a server that answers for that time alone. What is stored of the series is
/// theirs then, and not what came in.
#[tokio::test]
async fn what_was_changed_between_two_steps_stays() {
    for (kind, is_changed) in [
        (Kind::There, false),
        (Kind::There, true),
        (Kind::Apart, false),
        (Kind::Apart, true),
    ] {
        let mut world = World::new(kind).await;
        let import = begun(&world, 1).await;
        let mut made = makes(&mut world, "Rowing");
        if let ItemCall::Event(call) = &mut made.call
            && let EventWork::Create { draft, .. } = &mut call.work
        {
            draft.says.repeats = Some(Some(rule(1, 4)));
        }
        send(&world, import, step(1, (0, 2), made)).await;
        while world.ask(0, Fate::Fine).await {}
        let part = world.store.import_part(import, 1, 0).await.unwrap();
        let (name, kept) = part.unwrap();
        let seen = EventSeen {
            id: name.clone(),
            occurrence: Some(key(27)),
        };
        let note = String::new();
        let call = world.event_call(0, EventWork::Delete { seen, note });
        let next = step(1, (1, 2), change_of(&world, call, kept.clone()));
        assert_eq!(send(&world, import, next).await, ThingSent::Go);
        if is_changed {
            world.server.change(name.as_str(), |item: &mut Item| {
                "Mine".clone_into(&mut item.title);
            });
        }
        let news = world.server.news(name.as_str(), true);
        let read = world.store.put_read_event(world.calendars[0], news);
        read.await.unwrap();
        let store = world.store.clone();
        let due = store.items_to_ask(moment(99)).await.unwrap().remove(0);
        assert!(
            store
                .ask_item_change(due.id, moment(99))
                .await
                .unwrap()
                .is_some()
        );
        let left_out = EventNews::LeftOut {
            series: name.clone(),
            key: key(27),
        };
        let outcome = ItemOutcome::Event(EventOutcome::Done(saved(vec![left_out])));
        let done = store.item_change_done(due.id, outcome, None, moment(99));
        done.await.unwrap();
        store.settle_import_things(import).await.unwrap();
        let (_, known) = store.import_part(import, 1, 0).await.unwrap().unwrap();
        assert_eq!(known, kept.filter(|_| !is_changed), "{kind:?}");
        finish(&world, import).await;
        set(&world, import, ImportState::Removing).await;
        let sums = take_out(&mut world, import).await;
        let stays = u64::from(is_changed);
        assert_eq!((sums.unnamed, sums.removed), (stays, 1 - stays), "{kind:?}");
        assert_eq!(world.server.items.contains_key(name.as_str()), is_changed);
    }
}

/// What was kept of an event is gone when it is to be taken out, or goes while its deletion waits.
#[tokio::test]
async fn what_nobody_knows_any_more_stays() {
    for is_late in [false, true] {
        let mut world = World::new(Kind::Files).await;
        let (import, made) = one_in(&mut world).await;
        let name = made.remote_id.clone().unwrap();
        world.server.change(name.as_str(), |item: &mut Item| {
            "Mine".clone_into(&mut item.title);
        });
        world.sync().await;
        finish(&world, import).await;
        set(&world, import, ImportState::Removing).await;
        if is_late {
            // Its text is in a file by now, and that breaks.
            let hash = crate::contents::Hash::of(b"x");
            let store = world.store.clone();
            let call = world.event_call(0, delete(name.as_str()));
            let change = change_of(&world, call, made.kept.clone());
            store
                .remove_import_thing(import, made, Some(change))
                .await
                .unwrap();
            let sql = "UPDATE change_kept SET text = NULL, file = ?1";
            let broken = store.call(move |connection, _| {
                connection
                    .pragma_update(None, "foreign_keys", false)
                    .unwrap();
                assert_eq!(connection.execute(sql, [hash.0]).unwrap(), 1);
                connection
                    .pragma_update(None, "foreign_keys", true)
                    .unwrap();
                Ok(())
            });
            broken.await.unwrap();
            // It does not go out with what is there now.
            let due = store.items_to_ask(moment(99)).await.unwrap();
            assert_eq!(due.len(), 1);
            let asked = store.ask_item_change(due[0].id, moment(99)).await;
            assert_eq!(asked.unwrap(), None);
        } else {
            let forgotten = world.store.call(|connection, _| {
                let sql = "UPDATE import_made SET kept = NULL, kept_file = NULL";
                assert_eq!(connection.execute(sql, []).unwrap(), 1);
                Ok(())
            });
            forgotten.await.unwrap();
        }
        let sums = take_out(&mut world, import).await;
        assert_eq!((sums.there, sums.unnamed, sums.removed), (1, 1, 0));
        assert_eq!(world.server.items[name.as_str()].title, "Mine");
    }
}

/// Nobody can wait for the answer to one that is with its server. The import ends and says so; the change itself stays, as the user may
/// have to do with what it makes by now, and what becomes of it is no more the import's.
#[tokio::test]
async fn what_nobody_can_wait_for_is_left_and_told_as_not_certain() {
    let mut world = World::new(Kind::Files).await;
    let import = begun(&world, 3).await;
    let store = world.store.clone();
    for thing in [1, 2] {
        let made = makes(&mut world, "Regatta");
        send(&world, import, step(thing, (0, 2), made)).await;
    }
    let change = store.waiting_items().await.unwrap()[0].id;
    let asked = ask(&world, change).await;
    set(&world, import, ImportState::Stopping).await;
    // It is none of the contacts'.
    let left = store.leave_import_things(import, ImportKind::Contacts);
    left.await.unwrap();
    assert_eq!(store.import_calls(import).await.unwrap(), 1);
    let left = store.leave_import_things(import, ImportKind::Calendar);
    left.await.unwrap();
    assert_eq!(store.import_calls(import).await.unwrap(), 0);
    let before = sums(&world, import).await;
    assert_eq!((before.unsure, before.asked, before.waiting), (1, 0, 2));
    assert_eq!(words(&world, import).await, ["unsure"]);
    let result = ImportResult::default();
    let ended = store.end_import(import, ImportState::Stopped, result, Vec::new(), moment(2));
    assert!(ended.await.unwrap());

    let waiting = store.waiting_items().await.unwrap();
    assert_eq!(waiting.len(), 1);
    assert!(waiting[0].id == change && !waiting[0].is_import);
    let outcome = world.server.call(&asked);
    end(&world, change, outcome).await;
    assert_eq!(store.waiting_items().await.unwrap(), []);
    assert_eq!(sums(&world, import).await, before);
    assert_eq!(words(&world, import).await, ["unsure"]);
}

async fn finish(world: &World, import: ImportId) {
    set(world, import, ImportState::Checking).await;
    let result = ImportResult::default();
    let ended = world
        .store
        .end_import(import, ImportState::Done, result, Vec::new(), moment(2));
    assert!(ended.await.unwrap());
}

/// Nothing may be asked twice, or be forgotten: an import with an event on its way has no end, and a stop takes back what nobody was asked
/// for.
#[tokio::test]
async fn an_import_ends_when_every_event_has_its_outcome() {
    let mut world = World::new(Kind::Files).await;
    let import = begun(&world, 3).await;
    let store = world.store.clone();
    for thing in [1, 2] {
        let made = makes(&mut world, "Regatta");
        send(&world, import, step(thing, (0, 2), made)).await;
    }
    // The first one is with its server.
    let change = store.waiting_items().await.unwrap()[0].id;
    let asked = ask(&world, change).await;
    set(&world, import, ImportState::Stopping).await;
    assert_eq!(store.withdraw_import_things(import).await.unwrap(), 1);
    let stop = || {
        store.end_import(
            import,
            ImportState::Stopped,
            ImportResult::default(),
            Vec::new(),
            moment(2),
        )
    };
    assert!(!stop().await.unwrap());
    let outcome = world.server.call(&asked);
    end(&world, change, outcome).await;
    // It is in without its second step, and that is told.
    assert_eq!(store.withdraw_import_things(import).await.unwrap(), 0);
    assert_eq!(words(&world, import).await, ["something"]);
    let before = sums(&world, import).await;
    assert_eq!((before.there, before.waiting), (1, 2));
    assert!(stop().await.unwrap());
    assert_eq!(store.waiting_items().await.unwrap(), []);
    let more = makes(&mut world, "Late");
    let late = send(&world, import, step(3, (0, 1), more)).await;
    assert_eq!(late, ThingSent::NotNow);

    // The numbers stay when the rows go.
    let later =
        my_mail_model::Timestamp::from_unix_millis(moment(2).unix_millis() + 40 * 86_400_000);
    store.tidy_imports(later).await.unwrap();
    let left = store.import_things_to_remove(import, 9).await.unwrap();
    assert_eq!(left, []);
    assert_eq!(sums(&world, import).await.there, 1);
    let left = store
        .call(|connection, _| {
            let count =
                "SELECT (SELECT count(*) FROM import_things) + (SELECT count(*) FROM import_made)";
            Ok(connection
                .query_row(count, [], |row| row.get::<_, i64>(0))
                .unwrap())
        })
        .await
        .unwrap();
    assert_eq!(left, 0);
}

/// A change can go without a word, with its calendar. Then nobody knows, and that is told.
#[tokio::test]
async fn a_change_that_vanished_is_noticed() {
    let mut world = World::new(Kind::Files).await;
    let import = begun(&world, 3).await;
    let store = world.store.clone();
    let made = makes(&mut world, "Regatta");
    send(&world, import, step(1, (0, 1), made)).await;
    store
        .step(|db| db.run("DELETE FROM item_changes", []))
        .await
        .unwrap();
    store.settle_import_things(import).await.unwrap();
    assert_eq!(sums(&world, import).await.unsure, 1);
    // A second one asked again and again without an answer.
    let made = makes(&mut world, "Dinner");
    send(&world, import, step(2, (0, 1), made)).await;
    let change = store.waiting_items().await.unwrap()[0].id;
    for _ in 0..MOST_TRIES {
        ask(&world, change).await;
        let again = store.item_change_again(change, moment(0), Some("busy".to_owned()), true);
        again.await.unwrap();
    }
    store.settle_import_things(import).await.unwrap();
    assert_eq!(sums(&world, import).await.unsure, 2);
    assert_eq!(words(&world, import).await, ["unsure", "unsure"]);
    // And the last goes with all others of its kind.
    let failed = store.fail_import_things(import, ImportKind::Calendar, "calendar".to_owned());
    assert_eq!(failed.await.unwrap(), 1);
    assert_eq!(
        words(&world, import).await,
        ["unsure", "unsure", "calendar"]
    );
    assert_eq!(waiting(&world, import).await, []);
}

/// The calendar is made first, and is an ordinary waiting change as well.
#[tokio::test]
async fn the_calendar_is_made_for_the_import() {
    for is_made in [true, false] {
        let mut world = World::new(Kind::Files).await;
        let import = begun(&world, 1).await;
        let store = world.store.clone();
        let work = CalendarWork::Create {
            key: world.key(),
            name: "Imported (2)".to_owned(),
            colour: None,
            known: vec![id("main"), id("other")],
        };
        let make = |world: &mut World, work: CalendarWork| {
            let at = world.tick();
            change_of(world, ItemCall::Calendar(CalendarCall { work, at }), None)
        };
        let call = make(&mut world, work);
        for expected in [ThingSent::Go, ThingSent::NotNow] {
            let name = text("Imported (2)");
            let sent = store.make_import_target(import, ImportKind::Calendar, name, call.clone());
            assert_eq!(sent.await.unwrap(), expected);
        }
        let target = store.import_targets(import).await.unwrap().remove(0);
        assert_eq!((target.state, target.chosen), (TargetState::Asked, 1));
        assert_eq!(target.name, text("Imported (2)"));
        let change = store.waiting_items().await.unwrap()[0].id;
        if is_made {
            ask(&world, change).await;
            let saved = CalendarOutcome::Saved {
                calendar: Box::new(calendar_record("new", false)),
                is_as_wished: true,
            };
            end(&world, change, ItemOutcome::Calendar(saved)).await;
        } else {
            ask(&world, change).await;
            let failed = store.item_change_failed(change, "refused".to_owned());
            failed.await.unwrap();
            store.settle_import_things(import).await.unwrap();
        }
        let target = store.import_targets(import).await.unwrap().remove(0);
        assert_eq!(store.waiting_items().await.unwrap(), []);
        if !is_made {
            assert_eq!(target.state, TargetState::Refused);
            continue;
        }
        assert_eq!(target.state, TargetState::There);
        assert_eq!(target.remote_id.as_deref(), Some("new"));

        // It goes again when nothing is in it, which whoever asks knows.
        finish_without_things(&world, import).await;
        let remove = CalendarWork::Delete {
            calendar: "new".parse::<RemoteId>().unwrap(),
        };
        let call = make(&mut world, remove);
        let removed = store.remove_import_target(import, ImportKind::Calendar, call);
        assert!(removed.await.unwrap());
        let change = store.waiting_items().await.unwrap()[0].id;
        ask(&world, change).await;
        end(&world, change, ItemOutcome::Calendar(CalendarOutcome::Gone)).await;
        let target = store.import_targets(import).await.unwrap().remove(0);
        assert_eq!(target.state, TargetState::Removed);
    }
}

/// An import that is being taken out again, of which nothing is left but the calendar made for it: number 3 of the world.
async fn with_its_calendar() -> (World, ImportId) {
    let mut world = World::new(Kind::Files).await;
    let import = begun(&world, 1).await;
    let work = CalendarWork::Create {
        key: world.key(),
        name: "Imported".to_owned(),
        colour: None,
        known: vec![id("main"), id("other")],
    };
    let at = world.tick();
    let call = change_of(&world, ItemCall::Calendar(CalendarCall { work, at }), None);
    let sent = world
        .store
        .make_import_target(import, ImportKind::Calendar, text("Imported"), call);
    assert_eq!(sent.await.unwrap(), ThingSent::Go);
    let change = only(&world).await.id;
    ask(&world, change).await;
    let saved = CalendarOutcome::Saved {
        calendar: Box::new(calendar_record("new", false)),
        is_as_wished: true,
    };
    end(&world, change, ItemOutcome::Calendar(saved)).await;
    world.server.calendars.push("new".to_owned());
    finish_without_things(&world, import).await;
    (world, import)
}

/// The server said that nothing is in it.
async fn remove_calendar(world: &mut World, import: ImportId) -> bool {
    let work = CalendarWork::Delete {
        calendar: id("new"),
    };
    let at = world.tick();
    let call = change_of(world, ItemCall::Calendar(CalendarCall { work, at }), None);
    let removed = world
        .store
        .remove_import_target(import, ImportKind::Calendar, call);
    removed.await.unwrap()
}

/// What the user has on its way into the calendar of an import.
#[derive(Debug, Clone, Copy)]
enum Own {
    /// A new event that can still be undone.
    Held,
    /// One that goes to the server next.
    Ready,
    /// One the server was asked for.
    Asked,
    /// One the server refused.
    Failed,
    /// One the user is asked about.
    Question,
    /// An event out of their main calendar.
    Moving,
    /// The same, which did not work.
    FailedMove,
    /// Another name for the calendar.
    Renamed,
}

/// The server knows nothing of it yet, and nobody asked the user: the calendar stays, and the import doesn't count it as gone.
#[tokio::test]
async fn a_calendar_the_user_has_something_on_its_way_to_stays() {
    for own in [
        Own::Held,
        Own::Ready,
        Own::Asked,
        Own::Failed,
        Own::Question,
        Own::Moving,
        Own::FailedMove,
        Own::Renamed,
    ] {
        let (mut world, import) = with_its_calendar().await;
        let store = world.store.clone();
        let added = match own {
            Own::Held => world.create_held(3, "Mine", 5, moment(9)).await,
            Own::Ready | Own::Asked | Own::Failed | Own::Question => {
                world.create(3, "Mine", 5, None).await
            }
            Own::Moving | Own::FailedMove => {
                let name = world.server.create(Item::new(0, "Mine", 5, None));
                world.sync().await;
                world.count().await;
                let event = shown(&world, "Mine").await.event;
                let call = match to_other(&mut world, &name) {
                    ItemCall::Move(call) => ItemCall::Move(MoveCall {
                        to: id("new"),
                        ..call
                    }),
                    other => panic!("{other:?}"),
                };
                world.add(call, Some(event), None).await
            }
            Own::Renamed => {
                let work = CalendarWork::Change {
                    calendar: id("new"),
                    name: Some("Rowing".to_owned()),
                    colour: None,
                };
                let call = calendar_work(&mut world, work);
                world.add(call, None, None).await
            }
        };
        assert!(matches!(added, ItemsAdded::Step(_)), "{own:?}");
        let change = only(&world).await.id;
        match own {
            Own::Asked => {
                ask(&world, change).await;
            }
            Own::Failed | Own::FailedMove => {
                let failed = store.item_change_failed(change, "no".to_owned());
                failed.await.unwrap();
            }
            Own::Question => {
                let asks = store.item_change_question(change, "really".to_owned());
                asks.await.unwrap();
            }
            Own::Held | Own::Ready | Own::Moving | Own::Renamed => {}
        }
        let before = only(&world).await;
        assert!(!remove_calendar(&mut world, import).await, "{own:?}");
        // Nothing was stored, and what waited is as it was.
        assert_eq!(only(&world).await, before, "{own:?}");
        assert_eq!(store.import_calls(import).await.unwrap(), 0, "{own:?}");
        let target = store.import_targets(import).await.unwrap().remove(0);
        assert_eq!(target.state, TargetState::There, "{own:?}");
        assert!(target.is_in_use, "{own:?}");
        let calendars = store.calendars().await.unwrap();
        assert!(calendars.iter().all(|own| !own.is_going), "{own:?}");
    }
}

/// The server got it after it was asked whether anything is there, and before the deletion was stored.
#[tokio::test]
async fn a_calendar_that_was_empty_a_moment_ago_stays() {
    let (mut world, import) = with_its_calendar().await;
    world.create(3, "Mine", 5, None).await;
    assert!(world.ask(0, Fate::Fine).await);
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
    assert!(!remove_calendar(&mut world, import).await);
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
    let titles = world.server.items.values().map(|own| own.title.as_str());
    assert_eq!(titles.collect::<Vec<_>>(), ["Mine"]);
}

/// The server said that something is in it, or that it is gone: nothing has to be deleted, and why is kept.
#[tokio::test]
async fn why_a_calendar_needs_no_deletion_is_noted() {
    for (is_in_use, state) in [(true, TargetState::There), (false, TargetState::Removed)] {
        let (world, import) = with_its_calendar().await;
        let store = world.store.clone();
        // Only while the import is taken out, and only of what it made.
        let other = store.note_import_target(import, ImportKind::Contacts, is_in_use);
        other.await.unwrap();
        let target = store.import_targets(import).await.unwrap().remove(0);
        assert_eq!(
            (target.state, target.is_in_use),
            (TargetState::There, false)
        );
        let noted = store.note_import_target(import, ImportKind::Calendar, is_in_use);
        noted.await.unwrap();
        let target = store.import_targets(import).await.unwrap().remove(0);
        assert_eq!((target.state, target.is_in_use), (state, is_in_use));
        assert_eq!(store.waiting_items().await.unwrap(), []);
    }
}

/// What was taken back leaves nothing behind, and nothing comes into a calendar that is being deleted.
#[tokio::test]
async fn a_calendar_goes_once_nothing_of_the_users_is_left_in_it() {
    let (mut world, import) = with_its_calendar().await;
    let ItemsAdded::Step(step) = world.create_held(3, "Mine", 5, moment(9)).await else {
        panic!("not stored");
    };
    assert!(!remove_calendar(&mut world, import).await);
    assert!(world.store.undo_item_step(step).await.unwrap());
    assert!(remove_calendar(&mut world, import).await);
    let late = world.create(3, "Late", 6, None).await;
    assert_eq!(late, ItemsAdded::Gone);
    // It is stored once, and what waits there now is that alone.
    assert!(!remove_calendar(&mut world, import).await);
    let store = world.store.clone();
    for is_in_use in [true, false] {
        let noted = store.note_import_target(import, ImportKind::Calendar, is_in_use);
        noted.await.unwrap();
    }
    let target = store.import_targets(import).await.unwrap().remove(0);
    assert_eq!(
        (target.state, target.is_in_use),
        (TargetState::There, false)
    );
    let change = only(&world).await.id;
    ask(&world, change).await;
    end(&world, change, ItemOutcome::Calendar(CalendarOutcome::Gone)).await;
    let target = world.store.import_targets(import).await.unwrap().remove(0);
    assert_eq!(target.state, TargetState::Removed);
}

async fn finish_without_things(world: &World, import: ImportId) {
    let none = world
        .store
        .fail_import_things(import, ImportKind::Calendar, "calendar".to_owned());
    none.await.unwrap();
    finish(world, import).await;
    set(world, import, ImportState::Removing).await;
}
