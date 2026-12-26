//! Contacts that come in from a file: into a group made for them, each by a waiting change like the user's own, and out again.

use my_mail_model::{ContactCall, ContactWork, FolderName, GroupKey, Kept, RemoteId};

use super::world::{Fate, Kind, Somebody, World, card, id, moment};
use crate::{
    FileText, ImportId, ImportKind, ImportPlan, ImportResult, ImportShelf, ImportState,
    ImportTarget, ItemCall, MadeThing, NewItemChange, TargetState, ThingSent, ThingStep,
};

fn text(text: &str) -> FileText {
    FileText::new(text.to_owned())
}

async fn set(world: &World, import: ImportId, state: ImportState) {
    let set = world.store.set_import_state(import, state, None, moment(1));
    assert!(set.await.unwrap());
}

/// An import of two contacts that runs.
async fn begun(world: &World) -> ImportId {
    let store = &world.store;
    let import = store.new_import(ImportKind::Mail, text("club.vcf"), moment(1));
    let import = import.await.unwrap();
    let found = ImportShelf {
        shelf: 1,
        kind: ImportKind::Contacts,
        name: FolderName::new("club"),
        is_wanted: false,
    };
    assert!(store.add_import_shelf(import, found).await.unwrap());
    assert!(
        store
            .add_import_things(import, 1, vec![0, 90])
            .await
            .unwrap()
    );
    let plan = ImportPlan {
        account: world.accounts[0],
        record: text("{}"),
        target_folder: None,
        new_name: None,
        folders: Vec::new(),
        shelves: vec![1],
        things_name: Some(text("Imported")),
        losses: Vec::new(),
    };
    assert!(store.begin_import(import, plan).await.unwrap());
    set(world, import, ImportState::Running).await;
    import
}

fn change(world: &mut World, work: ContactWork, kept: Option<Kept>) -> NewItemChange {
    let at = world.tick();
    NewItemChange {
        account: world.accounts[0],
        call: ItemCall::Contact(ContactCall {
            place: id("main"),
            work,
            at,
        }),
        kept,
    }
}

async fn target(world: &World, import: ImportId) -> ImportTarget {
    let mut targets = world.store.import_targets(import).await.unwrap();
    assert_eq!(targets.len(), 1);
    targets.remove(0)
}

/// The group everything goes into, made where groups are something of their own.
async fn group(world: &mut World, import: ImportId) -> GroupKey {
    let store = world.store.clone();
    if world.servers[0].kind == Kind::Names {
        let named = store.name_import_group(import, text("Imported"), id("main"));
        named.await.unwrap();
        assert!(target(world, import).await.is_only_named);
        return GroupKey::Name("Imported".to_owned());
    }
    let work = ContactWork::CreateGroup {
        key: world.key(),
        name: "Imported".to_owned(),
        members: Vec::new(),
    };
    let wish = change(world, work, None);
    let sent = store.make_import_target(import, ImportKind::Contacts, text("Imported"), wish);
    assert_eq!(sent.await.unwrap(), ThingSent::Go);
    assert_eq!(target(world, import).await.state, TargetState::Asked);
    world.work().await;
    let made: RemoteId = target(world, import)
        .await
        .remote_id
        .unwrap()
        .parse()
        .unwrap();
    GroupKey::Item(made)
}

async fn send(world: &mut World, import: ImportId, thing: i64, name: &str, group: &GroupKey) {
    let work = ContactWork::Create {
        key: world.key(),
        card: Box::new(card(name, &[format!("{thing}@example.com")], "")),
        groups: vec![group.clone()],
    };
    let step = ThingStep {
        thing,
        step: 0,
        steps: 1,
        part: 0,
        change: change(world, work, None),
        lost: Vec::new(),
    };
    let sent = world.store.send_import_thing(import, step).await.unwrap();
    assert_eq!(sent, ThingSent::Go);
}

/// Both came in, with this for the first answer to each, and the import is over.
async fn both_in(kind: Kind, fate: Fate) -> (World, ImportId, Vec<MadeThing>) {
    let mut world = World::new(&[kind]).await;
    let import = begun(&world).await;
    let group = group(&mut world, import).await;
    let store = world.store.clone();
    let events = store.waiting_import_things(import, ImportKind::Calendar, 9);
    assert_eq!(events.await.unwrap(), []);
    let waiting = store.waiting_import_things(import, ImportKind::Contacts, 9);
    let waiting = waiting.await.unwrap();
    assert_eq!(waiting.len(), 2);
    drop(store);
    for (thing, name) in waiting.iter().zip(["Ann Lee", "Ben Fox"]) {
        send(&mut world, import, thing.id, name, &group).await;
        world.ask(0, fate).await;
        world.work().await;
    }
    world.store.settle_import_things(import).await.unwrap();
    assert_eq!(target(&world, import).await.sums.there, 2, "{kind:?}");
    assert_eq!(world.servers[0].there.people.len(), 2, "{kind:?}");
    world.sync().await;
    assert_eq!(world.boards().await, world.servers_boards());
    set(&world, import, ImportState::Checking).await;
    let result = ImportResult::default();
    let ended = world
        .store
        .end_import(import, ImportState::Done, result, Vec::new(), moment(2));
    assert!(ended.await.unwrap());
    set(&world, import, ImportState::Removing).await;
    let made = world
        .store
        .import_things_to_remove(import, 9)
        .await
        .unwrap();
    assert_eq!(made.len(), 2);
    (world, import, made)
}

async fn take_out(world: &mut World, import: ImportId, made: Vec<MadeThing>) {
    for one in made {
        let work = ContactWork::Delete {
            id: one.remote_id.clone().unwrap(),
        };
        let delete = change(world, work, one.kept.clone());
        let store = world.store.clone();
        store
            .remove_import_thing(import, one, Some(delete))
            .await
            .unwrap();
        world.work().await;
    }
    world.store.settle_import_things(import).await.unwrap();
    assert_eq!(world.store.import_calls(import).await.unwrap(), 0);
}

#[tokio::test]
async fn contacts_come_into_their_group_once_and_go_again() {
    for kind in [Kind::Names, Kind::Items, Kind::Files] {
        let (mut world, import, made) = both_in(kind, Fate::Fine).await;
        take_out(&mut world, import, made).await;
        assert!(world.servers[0].there.people.is_empty(), "{kind:?}");
        let sums = target(&world, import).await.sums;
        assert_eq!((sums.there, sums.removed, sums.changed), (0, 2, 0));
        if kind == Kind::Names {
            continue;
        }
        let group: RemoteId = target(&world, import)
            .await
            .remote_id
            .unwrap()
            .parse()
            .unwrap();
        let work = ContactWork::DeleteGroup {
            group: GroupKey::Item(group),
            members: Vec::new(),
        };
        let delete = change(&mut world, work, None);
        let store = world.store.clone();
        let removed = store.remove_import_target(import, ImportKind::Contacts, delete);
        assert!(removed.await.unwrap());
        world.work().await;
        assert_eq!(target(&world, import).await.state, TargetState::Removed);
        assert!(world.servers[0].there.boards.is_empty(), "{kind:?}");
    }
}

/// Somebody the user puts into the group of an import, and who isn't at the server yet or was refused there, is still to be in it: the group
/// stays until that is over.
#[tokio::test]
async fn a_group_the_user_puts_somebody_into_stays() {
    for (kind, is_refused) in [
        (Kind::Items, false),
        (Kind::Items, true),
        (Kind::Files, false),
        (Kind::Files, true),
    ] {
        let (mut world, import, made) = both_in(kind, Fate::Fine).await;
        take_out(&mut world, import, made).await;
        let remote = target(&world, import).await.remote_id.unwrap();
        let group = GroupKey::Item(id(&remote));
        let work = ContactWork::Create {
            key: world.key(),
            card: Box::new(card("Eve Moss", &["eve@example.com".to_owned()], "")),
            groups: vec![group.clone()],
        };
        world.add(vec![(0, "main", work, None)], !is_refused).await;
        if is_refused {
            assert!(world.ask(0, Fate::Refused).await);
        }
        let store = world.store.clone();
        let waiting = store.waiting_items().await.unwrap();
        assert_eq!(waiting.len(), 1, "{kind:?}");
        for is_free in [false, true] {
            if is_free {
                if is_refused {
                    assert!(store.let_item_change_go(waiting[0].id).await.unwrap());
                } else {
                    assert!(store.undo_item_step(waiting[0].step).await.unwrap());
                }
            }
            let work = ContactWork::DeleteGroup {
                group: group.clone(),
                members: Vec::new(),
            };
            let delete = change(&mut world, work, None);
            let removed = store.remove_import_target(import, ImportKind::Contacts, delete);
            assert_eq!(removed.await.unwrap(), is_free, "{kind:?} {is_refused}");
            if !is_free {
                assert_eq!(store.waiting_items().await.unwrap(), waiting);
                let own = target(&world, import).await;
                assert_eq!((own.state, own.is_in_use), (TargetState::There, true));
            }
        }
    }
}

/// Somebody came into it after it was looked at, and before the deletion was stored. Nothing waits any more.
#[tokio::test]
async fn a_group_that_was_empty_a_moment_ago_stays() {
    for kind in [Kind::Items, Kind::Files] {
        let (mut world, import, made) = both_in(kind, Fate::Fine).await;
        take_out(&mut world, import, made).await;
        let remote = target(&world, import).await.remote_id.unwrap();
        let group = GroupKey::Item(id(&remote));
        let work = ContactWork::Create {
            key: world.key(),
            card: Box::new(card("Eve Moss", &["eve@example.com".to_owned()], "")),
            groups: vec![group.clone()],
        };
        world.add(vec![(0, "main", work, None)], false).await;
        world.work().await;
        world.sync().await;
        let store = world.store.clone();
        assert_eq!(store.waiting_items().await.unwrap(), [], "{kind:?}");
        let work = ContactWork::DeleteGroup {
            group,
            members: Vec::new(),
        };
        let delete = change(&mut world, work, None);
        let removed = store.remove_import_target(import, ImportKind::Contacts, delete);
        assert!(!removed.await.unwrap(), "{kind:?}");
        assert_eq!(store.waiting_items().await.unwrap(), [], "{kind:?}");
        let own = target(&world, import).await;
        assert_eq!((own.state, own.is_in_use), (TargetState::There, true));
        assert_eq!(world.boards().await, world.servers_boards(), "{kind:?}");
    }
}

/// The answer to them was lost. What the server says when it is asked again can be what somebody made of them by then, so nobody knows what
/// was ours: they stay, and are counted as staying.
#[tokio::test]
async fn contacts_whose_answer_was_lost_stay() {
    for kind in [Kind::Names, Kind::Items, Kind::Files] {
        let (mut world, import, made) = both_in(kind, Fate::LostAnswer).await;
        take_out(&mut world, import, made).await;
        assert_eq!(world.servers[0].there.people.len(), 2, "{kind:?}");
        let sums = target(&world, import).await.sums;
        assert_eq!((sums.there, sums.unnamed, sums.removed), (2, 2, 0));
    }
}

/// Who was changed since stays, and who got another id in the meantime is found.
#[tokio::test]
async fn a_contact_somebody_changed_stays() {
    for kind in [Kind::Names, Kind::Items, Kind::Files] {
        let (mut world, import, made) = both_in(kind, Fate::Fine).await;
        let first = made[0].remote_id.clone().unwrap();
        let second = made[1].remote_id.clone().unwrap();
        world.servers[0].change(first.as_str(), |one: &mut Somebody| {
            "Ann Fox".clone_into(&mut one.name);
        });
        if kind == Kind::Items {
            world.servers[0].rename(second.as_str());
            world.sync().await;
        }
        let made = world
            .store
            .import_things_to_remove(import, 9)
            .await
            .unwrap();
        take_out(&mut world, import, made).await;
        let left: Vec<_> = world.servers[0].there.people.values().collect();
        assert_eq!(left.len(), 1, "{kind:?}");
        assert_eq!(left[0].name, "Ann Fox");
        let sums = target(&world, import).await.sums;
        assert_eq!((sums.there, sums.removed, sums.changed), (1, 1, 1));
    }
}
