//! The copies of files that go with events: whose they are, and when they go.

use my_mail_model::{
    EventDraft, EventSeen, EventWish, EventWork, FilesWish, ItemChangeId, NewEventFile,
    OccurrenceTime, Timestamp,
};

use super::world::{Kind, World, moment, time};
use crate::StoreError;
use crate::calendars::changes::{Exchanged, ItemCall, ItemsAdded, NewItemChange};
use crate::calendars::keeps::EventDraftRow;
use crate::draft_files::Copied;

fn copy(world: &World, content: &str) -> Copied {
    let copied = world
        .store
        .copy_for_draft(&mut content.as_bytes(), 100, &|| true);
    copied.unwrap()
}

fn row(world: &World, id: Option<i64>, files: &[&str]) -> EventDraftRow {
    EventDraftRow {
        id,
        account: world.account,
        calendar: Some(world.calendars[0]),
        event: None,
        is_change: false,
        fields: "{}".to_owned(),
        time: OccurrenceTime::Timed(moment(1), moment(2)),
        files: files.iter().map(|&file| file.to_owned()).collect(),
        changed_at: moment(3),
    }
}

fn wish(files: &[&str]) -> EventWish {
    let add = files.iter().map(|&file| NewEventFile {
        copy: file.to_owned(),
        name: "Plan.pdf".to_owned(),
        size: 4,
        sha256: [0; 32],
    });
    EventWish {
        files: Some(FilesWish {
            add: add.collect(),
            ..FilesWish::default()
        }),
        ..EventWish::default()
    }
}

fn new_event(world: &mut World, files: &[&str]) -> NewItemChange {
    let work = EventWork::Create {
        key: world.key(),
        draft: Box::new(EventDraft {
            time: time(4),
            says: wish(files),
        }),
    };
    NewItemChange {
        account: world.account,
        call: world.event_call(0, work),
        kept: None,
    }
}

fn is_there(world: &World, name: &str) -> bool {
    match world.store.open_draft_file(name) {
        Ok(_) => true,
        Err(StoreError::Io { .. }) => false,
        Err(error) => panic!("{error:?}"),
    }
}

async fn stop(world: &World, id: ItemChangeId) {
    let stopped = world
        .store
        .item_change_failed(id, "TooLarge: so".to_owned());
    stopped.await.unwrap();
}

/// A draft with two copies: its number and their names.
async fn with_two(world: &World) -> (i64, [String; 2]) {
    let copies = [copy(world, "one"), copy(world, "two")];
    let names = copies.each_ref().map(|copy| copy.stored().to_owned());
    let row = row(world, None, &[&names[0], &names[1]]);
    let kept = world.store.keep_event_draft_with(row, copies.into());
    (kept.await.unwrap(), names)
}

#[tokio::test]
async fn a_copy_stays_as_long_as_its_draft_has_it() {
    let mut world = World::new(Kind::Apart).await;
    let (draft, [one, two]) = with_two(&world).await;
    world.restart().await;
    let there = world.store.event_drafts().await.unwrap();
    let mut both = vec![one.clone(), two.clone()];
    both.sort_unstable();
    assert_eq!(there[0].files, both);
    world.store.tidy_event_files().await.unwrap();
    assert!(is_there(&world, &one) && is_there(&world, &two));

    // One is taken out again.
    let less = row(&world, Some(draft), &[&two]);
    world.store.keep_event_draft(less).await.unwrap();
    assert!(is_there(&world, &one), "until somebody tidies up");
    world.store.tidy_event_files().await.unwrap();
    assert!(!is_there(&world, &one) && is_there(&world, &two));

    // Thrown away, it can be brought back until then.
    world.store.drop_event_draft(draft).await.unwrap();
    let back = row(&world, None, &[&two]);
    let back = world.store.keep_event_draft(back).await.unwrap();
    world.store.tidy_event_files().await.unwrap();
    assert!(is_there(&world, &two));
    world.store.drop_event_draft(back).await.unwrap();
    world.store.tidy_event_files().await.unwrap();
    assert!(!is_there(&world, &two));
}

#[tokio::test]
async fn a_draft_that_cannot_be_kept_leaves_no_copy() {
    let world = World::new(Kind::Apart).await;
    let copied = copy(&world, "one");
    let name = copied.stored().to_owned();
    let row = EventDraftRow {
        account: my_mail_model::AccountId::random(),
        ..row(&world, None, &[&name])
    };
    let kept = world.store.keep_event_draft_with(row, vec![copied]).await;
    assert!(matches!(kept, Err(StoreError::NotFound { .. })), "{kept:?}");
    assert!(!is_there(&world, &name));
    let rows = world
        .store
        .step(|db| db.count("SELECT count(*) FROM event_files", []));
    assert_eq!(rows.await.unwrap(), 0);
}

#[tokio::test]
async fn what_was_sent_takes_its_copies_along_and_undo_brings_them_back() {
    let mut world = World::new(Kind::Apart).await;
    let (draft, [one, two]) = with_two(&world).await;
    let new = new_event(&mut world, &[&one, &two]);
    let send = world
        .store
        .send_event_draft(draft, new.clone(), None, Some(moment(9)));
    let ItemsAdded::Step(step) = send.await.unwrap() else {
        panic!("it is stored")
    };
    world.store.tidy_event_files().await.unwrap();
    assert!(is_there(&world, &one) && is_there(&world, &two));
    let back = world.store.undo_sent_draft(step).await.unwrap();
    assert_eq!(back, (true, Some(draft)));
    world.store.tidy_event_files().await.unwrap();
    assert_eq!(world.store.event_drafts().await.unwrap()[0].files.len(), 2);
    assert!(is_there(&world, &one) && is_there(&world, &two));

    // Sent for good, only the change needs them; and nobody once it is over.
    let send = world.store.send_event_draft(draft, new, None, None);
    assert!(matches!(send.await.unwrap(), ItemsAdded::Step(_)));
    assert_eq!(world.store.event_drafts().await.unwrap(), []);
    world.restart().await;
    // What mail does at the start leaves them alone.
    world
        .store
        .tidy_drafts(Timestamp::from_unix_millis(0), Vec::new())
        .await
        .unwrap();
    assert!(is_there(&world, &one) && is_there(&world, &two));
    let id = world.store.waiting_items().await.unwrap()[0].id;
    stop(&world, id).await;
    assert!(world.store.let_item_change_go(id).await.unwrap());
    // And at the start those that are left behind go.
    world
        .store
        .tidy_drafts(Timestamp::from_unix_millis(0), Vec::new())
        .await
        .unwrap();
    assert!(!is_there(&world, &one) && !is_there(&world, &two));
}

#[tokio::test]
async fn a_change_in_the_place_of_another_has_its_own_copies() {
    let mut world = World::new(Kind::Apart).await;
    let (draft, [one, two]) = with_two(&world).await;
    let new = new_event(&mut world, &[&one, &two]);
    let send = world.store.send_event_draft(draft, new.clone(), None, None);
    assert!(matches!(send.await.unwrap(), ItemsAdded::Step(_)));
    let id = world.store.waiting_items().await.unwrap()[0].id;
    stop(&world, id).await;
    // The same event, without the first file.
    let ItemCall::Event(mut call) = new.call.clone() else {
        panic!("it is about an event")
    };
    let EventWork::Create { draft, .. } = &mut call.work else {
        panic!("it makes one")
    };
    draft.says = wish(&[&two]);
    let replaced = world
        .store
        .replace_item_change(id, ItemCall::Event(call), None);
    assert!(replaced.await.unwrap());
    world.store.tidy_event_files().await.unwrap();
    assert!(!is_there(&world, &one) && is_there(&world, &two));

    // Another change in its place takes over what it names.
    stop(&world, id).await;
    let other = new_event(&mut world, &[&two]);
    let exchanged = world.store.exchange_item_change(id, other, Vec::new());
    let exchanged = exchanged.await.unwrap();
    assert!(matches!(exchanged, Exchanged::Added(ItemsAdded::Step(_))));
    world.store.tidy_event_files().await.unwrap();
    assert!(is_there(&world, &two));
}

#[tokio::test]
async fn only_a_wish_about_files_has_copies() {
    let mut world = World::new(Kind::Apart).await;
    let (draft, [one, _]) = with_two(&world).await;
    // Nothing of this change is about them, so they stay with the draft alone.
    let mut plain = new_event(&mut world, &[]);
    if let ItemCall::Event(call) = &mut plain.call {
        call.work = EventWork::Delete {
            seen: EventSeen {
                id: "e-1".parse().unwrap(),
                occurrence: None,
            },
            note: String::new(),
        };
    }
    let call = plain.call;
    let of_change = world.store.step(move |db| {
        crate::calendars::files::go_with(db, 1, &call)?;
        db.count(
            "SELECT count(*) FROM event_files WHERE change_id IS NOT NULL",
            [],
        )
    });
    assert_eq!(of_change.await.unwrap(), 0);
    // Whoever is removed leaves none behind.
    let account = world.account.to_string();
    let gone = world
        .store
        .step(move |db| db.run("DELETE FROM accounts WHERE id = ?1", [account]));
    assert_eq!(gone.await.unwrap(), 1);
    let rows = world
        .store
        .step(move |db| db.exists("SELECT 1 FROM event_drafts WHERE id = ?1", [draft]));
    assert!(!rows.await.unwrap());
    world.store.tidy_event_files().await.unwrap();
    assert!(!is_there(&world, &one));
}
