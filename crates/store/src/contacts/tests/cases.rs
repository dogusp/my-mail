//! What has to be so in particular: each rule of contacts once by itself.

use my_mail_model::{
    ContactField, ContactNews, ContactOutcome, ContactSaved, ContactWish, ContactWork, GroupKey,
    ItemChangeId, Kept, Member, RemoteId,
};

use super::super::*;
use super::world::{Fate, Kind, LATER, Somebody, World, card, id, moment, place_record};
use crate::{
    ItemCall, ItemEnd, ItemOutcome, ItemState, ItemsAdded, Store, StoreError, WaitingItem,
};

const MINUTE: i64 = 60_000;

pub(super) async fn one(kind: Kind, name: &str, address: &str) -> (World, String) {
    let mut world = World::new(&[kind]).await;
    let person = world.servers[0].add(Somebody::new(0, name, &[address]));
    world.sync().await;
    (world, person)
}

pub(super) fn renamed(open: &OpenContact, name: &str) -> ContactWork {
    ContactWork::Change {
        id: open.record.id.clone(),
        wish: Box::new(ContactWish {
            name: Some(card(name, &[], "").name),
            ..ContactWish::default()
        }),
    }
}

pub(super) fn deleted(open: &OpenContact) -> ContactWork {
    ContactWork::Delete {
        id: open.record.id.clone(),
    }
}

/// The user does something with a contact of the first account.
pub(super) async fn act(world: &mut World, open: &OpenContact, work: ContactWork) -> i64 {
    let kept = work.seen().and(open.kept.clone());
    match world.add(vec![(0, "main", work, kept)], false).await {
        ItemsAdded::Step(step) => step,
        other => panic!("{other:?}"),
    }
}

async fn create(world: &mut World, name: &str, address: &str) -> i64 {
    let work = ContactWork::Create {
        key: world.key(),
        card: Box::new(card(name, &[address.to_owned()], "")),
        groups: Vec::new(),
    };
    match world.add(vec![(0, "main", work, None)], false).await {
        ItemsAdded::Step(step) => step,
        other => panic!("{other:?}"),
    }
}

async fn only(world: &World) -> WaitingItem {
    let mut waiting = world.store.waiting_items().await.unwrap();
    assert_eq!(waiting.len(), 1);
    waiting.remove(0)
}

async fn end(world: &World, change: ItemChangeId, outcome: ContactOutcome) -> ItemEnd {
    let store = &world.store;
    let now = moment(world.now + 100);
    store.ask_item_change(change, now).await.unwrap().unwrap();
    let outcome = ItemOutcome::Contact(outcome);
    store
        .item_change_done(change, outcome, None, now)
        .await
        .unwrap()
}

fn done(news: Vec<ContactNews>) -> ContactOutcome {
    ContactOutcome::Done(ContactSaved {
        news,
        is_as_wished: true,
        missing: Vec::new(),
    })
}

async fn rows(world: &World, of: ContactsOf, order: ContactOrder) -> Vec<String> {
    let rows = world.store.contact_list(of, order, 0, 100).await.unwrap();
    rows.into_iter().map(|row| row.name).collect()
}

async fn all(world: &World) -> Vec<String> {
    rows(world, ContactsOf::All, ContactOrder::FirstName).await
}

pub(super) async fn run_sql(store: &Store, sql: &'static str, key: String) {
    store.step(move |db| db.run(sql, [key])).await.unwrap();
}

/// A change of a group names one address book and speaks of somebody in another: they stay where they are, whatever is read after it.
#[tokio::test]
async fn a_change_of_a_group_moves_nobody_to_another_address_book() {
    let mut world = World::new(&[Kind::Names]).await;
    let person = world.servers[0].add(Somebody::new(1, "Ann Lee", &["ann@example.com"]));
    world.sync().await;
    for (join, leave) in [(true, false), (false, true)] {
        let ann = Member {
            place: id("other"),
            id: id(&person),
            uid: None,
        };
        let work = ContactWork::ChangeMembers {
            group: GroupKey::Name("board".to_owned()),
            join: join.then(|| ann.clone()).into_iter().collect(),
            leave: leave.then_some(ann).into_iter().collect(),
        };
        world.add(vec![(0, "main", work, None)], false).await;
        // The answer comes after a list that knew of it already.
        assert!(world.ask(0, Fate::LostAnswer).await);
        world.sync().await;
        world.work().await;
        world.anew(0, 0).await;
        world.now += LATER;
        world.sync().await;
        assert_eq!(world.screen().await, world.servers_screen());
    }
}

// Lists that lag behind.

/// The engine asks every minute whether a contact whose making had no answer is there. The server shows it after ten minutes, or never;
/// either way the waiting ends, and nothing is made while it is not known.
#[tokio::test]
async fn asking_every_minute_whether_it_was_made_comes_to_an_end() {
    /// As the provider counts it.
    const KNOWN_AFTER: i64 = 10 * MINUTE;
    for is_there in [true, false] {
        let mut world = World::new(&[Kind::Items]).await;
        create(&mut world, "Ann Lee", "ann@example.com").await;
        let change = only(&world).await.id;
        let store = &world.store;
        let begin = world.now;
        let asked = store.ask_item_change(change, moment(begin)).await.unwrap();
        assert_eq!(asked.unwrap().last_at, None);
        let again = store.item_change_again(change, moment(begin), None, false);
        again.await.unwrap();
        let mut minutes = 0;
        loop {
            minutes += 1;
            assert!(minutes < 20, "it never ends");
            let now = moment(begin + minutes * MINUTE);
            if store.contact_changes_to_ask(now).await.unwrap().is_empty() {
                continue;
            }
            let asked = store.ask_item_change(change, now).await.unwrap().unwrap();
            let last = asked.last_at.unwrap();
            assert_eq!(
                last,
                moment(begin),
                "it counts from the request that may have arrived"
            );
            let is_known = now.unix_millis() - last.unix_millis() >= KNOWN_AFTER;
            if !is_known {
                let retry_at = now;
                store
                    .item_change_not_known_yet(change, retry_at, last)
                    .await
                    .unwrap();
                continue;
            }
            break;
        }
        assert_eq!(minutes, 10);
        if is_there {
            let name = world.servers[0].add(Somebody::new(0, "Ann Lee", &["ann@example.com"]));
            let news = vec![world.servers[0].read(&name)];
            let outcome = ItemOutcome::Contact(done(news));
            let now = moment(begin + 10 * MINUTE);
            let end = store.item_change_done(change, outcome, None, now).await;
            assert_eq!(end.unwrap(), ItemEnd::Over);
            assert_eq!(world.find(0, "Ann Lee").await.record.id.as_str(), name);
        } else {
            store
                .item_change_failed(change, "busy".to_owned())
                .await
                .unwrap();
            assert_eq!(only(&world).await.state, ItemState::Failed);
        }
    }
}

/// What we made is on no list for a while. It stays, a reading from the start included, and is asked for by itself once the lists have
/// to know it.
#[tokio::test]
async fn what_we_made_stays_while_the_lists_do_not_know_it() {
    let mut world = World::new(&[Kind::Items]).await;
    create(&mut world, "Ann Lee", "ann@example.com").await;
    world.lag = 100;
    world.work().await;
    let contact = world.find(0, "Ann Lee").await;
    for _ in 0..2 {
        world.anew(0, 0).await;
        world.sync().await;
        assert_eq!(world.find(0, "Ann Lee").await.id, contact.id);
        world.read_whole().await;
    }
    // Somebody deleted it before any list had it: no round ever says so.
    let name = contact.record.id.as_str().to_owned();
    world.servers[0].delete(&name);
    world.anew(0, 0).await;
    world.sync().await;
    world.now += LATER;
    world.read_whole().await;
    assert_eq!(all(&world).await, Vec::<String>::new());
}

/// A star changes no time at Google, so a list with the same time can be one from before it.
#[tokio::test]
async fn a_list_from_before_our_star_does_not_take_it_away() {
    let (mut world, _) = one(Kind::Items, "Ann Lee", "ann@example.com").await;
    let open = world.find(0, "Ann Lee").await;
    let star = ContactWork::Favourite {
        id: open.record.id.clone(),
        is_favourite: true,
    };
    act(&mut world, &open, star).await;
    world.work().await;
    world.lag = 1;
    world.anew(0, 0).await;
    world.sync().await;
    let open = world.find(0, "Ann Lee").await;
    assert!(open.record.is_favourite && open.has_to_be_read);
    // Somebody took it away meanwhile: the contact itself says it, once it has to know of our star.
    world.now += LATER;
    let name = open.record.id.as_str();
    world.servers[0].change(name, |one| one.star = false);
    world.read_whole().await;
    assert!(!world.find(0, "Ann Lee").await.record.is_favourite);
}

/// A list from before our change, and one from before we deleted.
#[tokio::test]
async fn an_older_list_brings_nothing_back() {
    let (mut world, _) = one(Kind::Items, "Ann Lee", "ann@example.com").await;
    let ben = world.servers[0].add(Somebody::new(0, "Ben Lee", &[]));
    world.sync().await;
    let open = world.find(0, "Ann Lee").await;
    act(&mut world, &open, renamed(&open, "Ann Fox")).await;
    let open = world.find(0, "Ben Lee").await;
    act(&mut world, &open, deleted(&open)).await;
    world.work().await;
    world.lag = 2;
    world.anew(0, 0).await;
    world.sync().await;
    assert_eq!(all(&world).await, ["Ann Fox"]);
    // Somebody brings the same back: it is newer than our deletion.
    world.tick();
    let mut back = Somebody::new(0, "Ben Lee", &[]);
    back.notes = "restored".to_owned();
    let there = world.servers[0].add(back);
    let one = world.servers[0].there.people.remove(&there).unwrap();
    world.servers[0].there.people.insert(ben.clone(), one);
    world.servers[0].change(&ben, |_| {});
    world.lag = 0;
    world.sync().await;
    assert_eq!(all(&world).await, ["Ann Fox", "Ben Lee"]);
}

// Parts and wholes.

#[tokio::test]
async fn a_part_is_not_taken_for_the_whole() {
    let mut world = World::new(&[Kind::Names]).await;
    let ann = world.servers[0].add(Somebody {
        notes: "a long note".to_owned(),
        ..Somebody::new(0, "Ann Lee", &[])
    });
    world.sync().await;
    let open = world.find(0, "Ann Lee").await;
    assert_eq!(open.record.card.notes, "a lon");
    assert!(open.has_to_be_read);
    assert_eq!(open.record.in_part, [ContactField::Notes]);
    // While its account is being removed nobody is asked for.
    for (is_going, count) in [(true, 0), (false, 1)] {
        let pending = world.store.set_removal_pending(world.accounts[0], is_going);
        pending.await.unwrap();
        let to_read = world.store.contacts_to_read(moment(LATER), 9).await;
        assert_eq!(to_read.unwrap().len(), count);
    }
    world.read_whole().await;
    let open = world.find(0, "Ann Lee").await;
    assert_eq!(open.record.card.notes, "a long note");
    assert!(!open.has_to_be_read);
    // The list has a part again: the whole stays, until it is read once more.
    world.servers[0].change(&ann, |one| "Ann Fox".clone_into(&mut one.name));
    world.sync().await;
    let open = world.find(0, "Ann Fox").await;
    assert_eq!(open.record.card.notes, "a long note");
    // One the part cannot be the beginning of is another note.
    world.servers[0].change(&ann, |one| "other words".clone_into(&mut one.notes));
    world.sync().await;
    let open = world.find(0, "Ann Fox").await;
    assert_eq!(open.record.card.notes, "other");
    assert!(open.has_to_be_read);
}

/// A change names somebody nobody knows yet, as they are on another page.
#[tokio::test]
async fn somebody_only_named_is_asked_for_and_not_shown() {
    let (mut world, _) = one(Kind::Items, "Ann Lee", "ann@example.com").await;
    let board = world.servers[0].add_board("board");
    world.sync().await;
    let ben = world.servers[0].add(Somebody::new(0, "Ben Lee", &[]));
    let ann = world.find(0, "Ann Lee").await;
    let member = Member {
        place: id("main"),
        id: ann.record.id.clone(),
        uid: None,
    };
    let work = ContactWork::ChangeMembers {
        group: GroupKey::Item(id(&board)),
        join: vec![member],
        leave: Vec::new(),
    };
    act(&mut world, &ann, work).await;
    let news = ContactNews::Members {
        group: GroupKey::Item(id(&board)),
        joined: vec![ann.record.id.clone(), id(&ben)],
        left: Vec::new(),
    };
    let change = only(&world).await.id;
    assert_eq!(end(&world, change, done(vec![news])).await, ItemEnd::Over);
    world.check().await;
    assert_eq!(all(&world).await, ["Ann Lee"]);
    let now = moment(world.now);
    let asked = world.store.contacts_to_read(now, 9).await.unwrap();
    assert_eq!(asked.len(), 1);
    assert_eq!(
        (asked[0].id.as_str(), asked[0].place.as_str()),
        (ben.as_str(), "main")
    );
    assert_eq!(asked[0].account, world.accounts[0]);
    world.read_whole().await;
    assert_eq!(all(&world).await, ["Ann Lee", "Ben Lee"]);
}

#[tokio::test]
async fn a_reading_with_something_nobody_could_name_takes_nothing_away() {
    let (mut world, name) = one(Kind::Files, "Ann Lee", "ann@example.com").await;
    let place = world.store.contact_places().await.unwrap()[0].id;
    for (unnamed, stuck, left) in [
        (1, Vec::new(), 1),
        (0, vec![id(&name)], 1),
        (0, Vec::new(), 0),
    ] {
        let news: Vec<_> = stuck.iter().cloned().map(ContactNews::Unreadable).collect();
        let page = ContactPage {
            unnamed,
            stuck,
            ..super::world::page(news, "c".to_owned(), true, false)
        };
        let now = world.tick();
        assert!(
            world
                .store
                .apply_contact_page(place, page, now)
                .await
                .unwrap()
        );
        assert_eq!(all(&world).await.len(), left);
        if unnamed == 0 && left == 1 {
            assert!(world.find(0, "Ann Lee").await.stuck_since.is_some());
        }
    }
}

// Ids that change.

/// The row stays the same one, with what only this computer knows, and calls that were not made name the new id.
#[tokio::test]
async fn a_contact_with_another_id_stays_the_same_one() {
    let (mut world, name) = one(Kind::Items, "Ann Lee", "ann@example.com").await;
    let open = world.find(0, "Ann Lee").await;
    world.store.set_star_here(open.id, true).await.unwrap();
    act(&mut world, &open, renamed(&open, "Ann Fox")).await;
    let to = world.servers[0].rename(&name);
    // A page brought the new one before anybody said that it is the same.
    let place = world.store.contact_places().await.unwrap()[0].id;
    let news = vec![world.servers[0].read(&to)];
    let page = super::world::page(news, "d0".to_owned(), false, false);
    let now = world.tick();
    world
        .store
        .apply_contact_page(place, page, now)
        .await
        .unwrap();
    assert_eq!(all(&world).await.len(), 2);
    world.sync().await;
    world.check().await;
    let after = world.find(0, "Ann Fox").await;
    assert_eq!((after.id, after.is_star_here), (open.id, true));
    let row = world.store.contact_row(open.id).await.unwrap().unwrap();
    assert!(row.is_favourite && row.is_star_here);
    assert_eq!(after.record.id.as_str(), to);
    let waiting = only(&world).await;
    let crate::ItemCall::Contact(call) = &waiting.call else {
        panic!("{waiting:?}")
    };
    assert_eq!(call.work.seen(), Some(&id(&to)));
    world.work().await;
    assert_eq!(world.servers[0].there.people[&to].name, "Ann Fox");
}

/// Somebody puts a contact into another folder while a change of it waits.
#[tokio::test]
async fn a_change_follows_its_contact_to_another_address_book() {
    let (mut world, name) = one(Kind::Names, "Ann Lee", "ann@example.com").await;
    let open = world.find(0, "Ann Lee").await;
    act(&mut world, &open, renamed(&open, "Ann Fox")).await;
    world.servers[0].change(&name, |one| one.place = 1);
    while world.page(0, 1, 9).await {}
    world.sync().await;
    world.check().await;
    let after = world.find(0, "Ann Fox").await;
    assert_eq!(after.id, open.id);
    let waiting = only(&world).await;
    let crate::ItemCall::Contact(call) = &waiting.call else {
        panic!("{waiting:?}")
    };
    assert_eq!(call.place.as_str(), "other");
    world.work().await;
    assert_eq!(world.servers[0].there.people[&name].name, "Ann Fox");
}

// One person.

#[tokio::test]
async fn one_person_in_two_accounts_is_one_row_until_they_are_separated() {
    let mut world = World::new(&[Kind::Items, Kind::Names]).await;
    world.servers[0].add(Somebody::new(0, "Ann Lee", &["ann@example.com"]));
    world.servers[1].add(Somebody::new(
        0,
        "Ann",
        &["ANN@example.com", "lee@example.org"],
    ));
    world.sync().await;
    assert_eq!(all(&world).await, ["Ann Lee"]);
    let counts = world.store.contact_counts().await.unwrap();
    assert_eq!((counts.all, counts.accounts.len()), (1, 2));
    let row = world
        .store
        .contact_list(ContactsOf::All, ContactOrder::FirstName, 0, 9);
    let contact = row.await.unwrap()[0].contact;
    let parts = world.store.open_person(contact).await.unwrap();
    assert_eq!(parts.len(), 2);
    // Found by an address only one of the two has.
    let asked = ["LEE@example.org", "nobody@example.com"].map(str::to_owned);
    let found = world.store.contacts_with(asked.to_vec()).await.unwrap();
    assert_eq!(found[0].as_ref().unwrap().contact, contact);
    assert_eq!(found[1], None);

    let ids: Vec<_> = parts.iter().map(|part| part.id).collect();
    world
        .store
        .set_contacts_apart(ids.clone(), true)
        .await
        .unwrap();
    world.check().await;
    assert_eq!(all(&world).await, ["Ann", "Ann Lee"]);
    world.restart().await;
    assert_eq!(all(&world).await.len(), 2);
    world.store.set_contacts_apart(ids, false).await.unwrap();
    assert_eq!(all(&world).await, ["Ann Lee"]);

    // An account that is being removed is nobody's, and is back if it is not.
    let account = world.accounts[0];
    world
        .store
        .set_removal_pending(account, true)
        .await
        .unwrap();
    world.check().await;
    assert_eq!(all(&world).await, ["Ann"]);
    world
        .store
        .set_removal_pending(account, false)
        .await
        .unwrap();
    world.check().await;
    assert_eq!(all(&world).await, ["Ann Lee"]);
}

/// "münchen.example" is sent as "xn--mnchen-3ya.example"; "munchen.example" is somebody else's.
#[tokio::test]
async fn one_address_written_in_two_ways_is_one_person() {
    let mut world = World::new(&[Kind::Items, Kind::Names]).await;
    world.servers[0].add(Somebody::new(0, "Ann Lee", &["ann@m\u{fc}nchen.example"]));
    world.servers[0].add(Somebody::new(0, "Ann Other", &["ann@munchen.example"]));
    world.sync().await;
    // As it was kept before.
    let old = "UPDATE contact_addresses SET address_key = lower(address) WHERE ?1 = ''";
    run_sql(&world.store, old, String::new()).await;
    world.servers[1].add(Somebody::new(0, "Ann", &["ANN@xn--mnchen-3ya.example"]));
    world.sync().await;
    assert_eq!(all(&world).await, ["Ann Lee", "Ann Other"]);
    let asked = [
        "ann@M\u{dc}NCHEN.example",
        "ann@xn--mnchen-3ya.example",
        "ann@munchen.example",
    ];
    let asked = asked.map(str::to_owned).to_vec();
    let found = world.store.contacts_with(asked).await.unwrap();
    let names: Vec<_> = found
        .iter()
        .flatten()
        .map(|one| one.name.as_str())
        .collect();
    assert_eq!(names, ["Ann Lee", "Ann Lee", "Ann Other"]);
    // And when an account goes: the two are looked at again.
    let account = world.accounts[1];
    let store = world.store.clone();
    store.set_removal_pending(account, true).await.unwrap();
    assert_eq!(all(&world).await, ["Ann Lee", "Ann Other"]);
    store.set_removal_pending(account, false).await.unwrap();
    assert_eq!(all(&world).await, ["Ann Lee", "Ann Other"]);
}

#[tokio::test]
async fn an_address_many_have_makes_nobody_one_person() {
    let mut world = World::new(&[Kind::Items, Kind::Names]).await;
    for number in 0..11 {
        for server in &mut world.servers {
            server.add(Somebody::new(
                0,
                &format!("N{number}"),
                &["info@example.com"],
            ));
        }
    }
    world.sync().await;
    world.check().await;
    assert_eq!(all(&world).await.len(), 22);
}

#[tokio::test]
async fn contacts_that_may_be_the_same_are_offered_once() {
    let mut world = World::new(&[Kind::Items]).await;
    let server = &mut world.servers[0];
    server.add(Somebody::new(0, "Ann Lee", &["ann@example.com"]));
    server.add(Somebody::new(0, "Lee Ann Fox", &["Ann@example.com"]));
    // A family has one address, and is not one person.
    server.add(Somebody::new(0, "Ben Lee", &["ann@example.com"]));
    server.add(Somebody::new(0, "Ann Lee", &["other@example.com"]));
    world.sync().await;
    let account = world.accounts[0];
    let twins = world.store.contact_twins(account).await.unwrap();
    assert_eq!(twins.len(), 1);
    assert_eq!(twins[0].same, SameBy::Address);
    let pair = vec![twins[0].other, twins[0].one];
    world.store.set_contacts_apart(pair, true).await.unwrap();
    assert_eq!(world.store.contact_twins(account).await.unwrap(), []);
}

// The list.

#[tokio::test]
async fn the_letters_are_the_whole_list_in_its_order() {
    let mut world = World::new(&[Kind::Items]).await;
    for name in [
        "Émile Zola",
        "emma Abel",
        "Zoë Eck",
        "42 Things",
        "Ann Zahn",
    ] {
        world.servers[0].add(Somebody::new(0, name, &[]));
    }
    world.servers[0].add(Somebody::new(0, "", &["9@example.com"]));
    world.sync().await;
    for order in [ContactOrder::FirstName, ContactOrder::LastName] {
        let of = [ContactsOf::All, ContactsOf::Account(world.accounts[0])];
        for of in of {
            let letters = world.store.contact_letters(of, order).await.unwrap();
            let total: u32 = letters.iter().map(|(_, count)| count).sum();
            assert_eq!(total, 6);
            assert_eq!(letters[0].0, None);
            let letters: String = letters.iter().filter_map(|(letter, _)| *letter).collect();
            let expected = match order {
                ContactOrder::FirstName => "aez",
                ContactOrder::LastName => "aetz",
            };
            assert_eq!(letters, expected);
        }
    }
    let names = rows(&world, ContactsOf::All, ContactOrder::FirstName).await;
    assert_eq!(
        names[2..],
        ["Ann Zahn", "Émile Zola", "emma Abel", "Zoë Eck"]
    );
    let second = world
        .store
        .contact_list(ContactsOf::All, ContactOrder::FirstName, 3, 1);
    assert_eq!(second.await.unwrap()[0].name, "Émile Zola");
}

#[tokio::test]
async fn a_star_is_the_servers_or_this_computers() {
    let mut world = World::new(&[Kind::Items, Kind::Names]).await;
    world.servers[0].add(Somebody {
        star: true,
        ..Somebody::new(0, "Ann Lee", &[])
    });
    world.servers[1].add(Somebody::new(0, "Ben Lee", &[]));
    world.servers[1].add(Somebody::new(0, "Cat Ode", &[]));
    world.sync().await;
    let ben = world.find(1, "Ben Lee").await;
    world.store.set_star_here(ben.id, true).await.unwrap();
    let favourites = rows(&world, ContactsOf::Favourites, ContactOrder::FirstName).await;
    assert_eq!(favourites, ["Ann Lee", "Ben Lee"]);
    assert_eq!(world.store.contact_counts().await.unwrap().favourites, 2);
    let letters = world
        .store
        .contact_letters(ContactsOf::Favourites, ContactOrder::FirstName)
        .await
        .unwrap();
    assert_eq!(letters, [(Some('a'), 1), (Some('b'), 1)]);
}

// Changes.

#[tokio::test]
async fn a_new_contact_in_a_new_group_is_there_at_once_and_goes_with_it() {
    let mut world = World::new(&[Kind::Items]).await;
    create(&mut world, "Ann Lee", "ann@example.com").await;
    let ann = world.find(0, "Ann Lee").await;
    let member = Member {
        place: id("main"),
        id: ann.record.id.clone(),
        uid: None,
    };
    let work = ContactWork::CreateGroup {
        key: world.key(),
        name: "board".to_owned(),
        members: vec![member],
    };
    world.add(vec![(0, "main", work, None)], false).await;
    assert_eq!(world.boards().await, [(0, "board".to_owned(), 1)]);
    let board = world.store.contact_groups().await.unwrap()[0].id;
    let gone = my_mail_model::ContactId::from_raw(999).unwrap();
    let stands = world
        .store
        .contacts_stand(vec![gone, ann.id])
        .await
        .unwrap();
    assert_eq!(stands[0], []);
    let [one] = &stands[1][..] else {
        panic!("{stands:?}");
    };
    assert_eq!(
        (one.contact, one.account, &*one.groups),
        (ann.id, ann.account, &[board][..])
    );
    // The group is not made before its member is, and without it when that is let go.
    let first = world
        .store
        .contact_changes_to_ask(moment(world.now + 9))
        .await
        .unwrap();
    assert_eq!(first.len(), 1);
    world
        .store
        .item_change_failed(first[0].id, "no".to_owned())
        .await
        .unwrap();
    assert!(world.store.let_item_change_go(first[0].id).await.unwrap());
    world.check().await;
    assert_eq!(all(&world).await, Vec::<String>::new());
    assert_eq!(world.boards().await, [(0, "board".to_owned(), 0)]);
    world.work().await;
    assert_eq!(world.boards().await, world.servers_boards());
}

/// The server made a contact, and somebody deleted it before we heard its id. What only names it goes on without it, and a call that
/// means nobody else ends with a word: no server ever hears of an id that is only ours.
#[tokio::test]
async fn a_new_contact_that_was_deleted_at_once_is_named_to_no_server() {
    for is_alone in [false, true] {
        let mut world = World::new(&[Kind::Items]).await;
        if !is_alone {
            create(&mut world, "Ben Lee", "ben@example.com").await;
            world.work().await;
        }
        create(&mut world, "Ann Lee", "ann@example.com").await;
        let known: Vec<_> = world.servers[0].there.people.keys().cloned().collect();
        assert!(world.ask(0, Fate::LostAnswer).await);
        let mut join = Vec::new();
        let names = ["Ann Lee", "Ben Lee"];
        for name in &names[..if is_alone { 1 } else { 2 }] {
            join.push(Member {
                place: id("main"),
                id: world.find(0, name).await.record.id.clone(),
                uid: None,
            });
        }
        let board = world.servers[0].add_board("board");
        world.page(0, 0, 9).await;
        let work = ContactWork::ChangeMembers {
            group: GroupKey::Item(id(&board)),
            join,
            leave: Vec::new(),
        };
        world.add(vec![(0, "main", work, None)], false).await;
        let mut people = world.servers[0].there.people.keys();
        let made = people.find(|name| !known.contains(name)).unwrap().clone();
        world.servers[0].delete(&made);
        world.work().await;
        let waiting = world.store.waiting_items().await.unwrap();
        if is_alone {
            assert_eq!(waiting.len(), 1);
            assert_eq!(waiting[0].problem.as_deref(), Some(crate::GONE));
            let again = world.store.retry_item_change(waiting[0].id);
            again.await.unwrap();
            assert_eq!(only(&world).await.state, ItemState::Failed);
        } else {
            assert!(waiting.is_empty(), "{waiting:?}");
            world.check().await;
        }
    }
}

/// Calendars and contacts have an engine each on one account: neither takes what is the other's, nor puts back what the other asks for.
#[tokio::test]
async fn the_calendars_engine_hears_nothing_of_contacts() {
    let mut world = World::new(&[Kind::Items]).await;
    create(&mut world, "Ann Lee", "ann@example.com").await;
    let store = world.store.clone();
    let now = moment(world.now + 9);
    assert_eq!(store.items_to_ask(now).await.unwrap(), []);
    let due = store.contact_changes_to_ask(now).await.unwrap();
    assert_eq!(due.len(), 1);
    assert!(
        store
            .ask_item_change(due[0].id, now)
            .await
            .unwrap()
            .is_some()
    );
    let account = world.accounts[0];
    assert_eq!(store.item_changes_after_start(account).await.unwrap(), 0);
    assert_eq!(only(&world).await.state, ItemState::Asked);
    assert_eq!(store.contact_changes_after_start(account).await.unwrap(), 1);
    assert_eq!(only(&world).await.state, ItemState::Ready);
}

/// Both sides changed the name, and only the user can say which it is. The change stays on the screen until then.
#[tokio::test]
async fn what_somebody_changed_meanwhile_is_asked_about() {
    let (mut world, name) = one(Kind::Items, "Ann Lee", "ann@example.com").await;
    let open = world.find(0, "Ann Lee").await;
    act(&mut world, &open, renamed(&open, "Ann Fox")).await;
    world.servers[0].change(&name, |one| "Ann Ode".clone_into(&mut one.name));
    world.work().await;
    let waiting = only(&world).await;
    assert_eq!(waiting.state, ItemState::Question);
    let fields = fields_changed_elsewhere(waiting.problem.as_deref().unwrap());
    assert_eq!(fields, Some(vec![ContactField::Name]));
    let row = world.store.contact_row(open.id).await.unwrap().unwrap();
    assert_eq!(
        (row.name.as_str(), row.waits),
        ("Ann Fox", crate::Waits::Question)
    );
    // "Keep mine" goes by what is there now.
    let now = world.find(0, "Ann Fox").await;
    let store = &world.store;
    assert!(
        store
            .replace_item_change(waiting.id, waiting.call, now.kept)
            .await
            .unwrap()
    );
    world.work().await;
    assert_eq!(world.servers[0].there.people[&name].name, "Ann Fox");
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
}

/// Somebody deleted a contact the user changed: the words stay with the change, and it can say whose they were.
#[tokio::test]
async fn a_change_of_a_contact_that_is_gone_says_whose_it_was() {
    let (mut world, name) = one(Kind::Names, "Ann Lee", "ann@example.com").await;
    let open = world.find(0, "Ann Lee").await;
    act(&mut world, &open, renamed(&open, "Ann Fox")).await;
    world.servers[0].delete(&name);
    world.work().await;
    world.check().await;
    let waiting = only(&world).await;
    assert_eq!(
        (waiting.state, waiting.problem.as_deref()),
        (ItemState::Failed, Some(crate::GONE))
    );
    assert_eq!(all(&world).await, Vec::<String>::new());
    let contact = waiting.contact.unwrap();
    let row = world.store.contact_row(contact).await.unwrap().unwrap();
    assert_eq!(row.name, "Ann Fox");
    assert!(world.store.let_item_change_go(waiting.id).await.unwrap());
    assert_eq!(world.store.contact_row(contact).await.unwrap(), None);
}

/// Somebody moves a contact while our deletion is on its way: it is gone at once, wherever it is by then.
#[tokio::test]
async fn a_deletion_ends_in_whichever_address_book_the_contact_is() {
    let (mut world, name) = one(Kind::Names, "Ann Lee", "ann@example.com").await;
    let open = world.find(0, "Ann Lee").await;
    act(&mut world, &open, deleted(&open)).await;
    assert!(world.ask(0, Fate::LostRequest).await);
    world.servers[0].change(&name, |one| one.place = 1);
    world.sync().await;
    world.work().await;
    assert_eq!(all(&world).await, Vec::<String>::new());
    world.check().await;
}

/// A change is on its way while somebody moves the contact, and the address book it went to is deleted. The contact stays until the change
/// is over, and nothing else waits for that: not the rest of what is left, and not the search index.
#[tokio::test]
async fn a_change_that_has_begun_holds_up_nothing_but_its_contact() {
    let (mut world, name) = one(Kind::Names, "Ann Lee", "ann@example.com").await;
    let open = world.find(0, "Ann Lee").await;
    act(&mut world, &open, renamed(&open, "Ann Fox")).await;
    assert!(world.ask(0, Fate::LostRequest).await);
    world.servers[0].change(&name, |one| one.place = 1);
    world.sync().await;
    let account = world.accounts[0];
    let count = |sql: &'static str| world.store.step(move |db| db.count(sql, []));
    let places = "SELECT count(*) FROM contact_places";
    let people = "SELECT count(*) FROM contacts";
    let main = vec![place_record("main")];
    let store = &world.store;
    store
        .put_contact_places(account, main.clone(), 0, moment(9))
        .await
        .unwrap();
    // As a version before had left it, with one after it that nothing waits for.
    let sql = "UPDATE contact_places SET remote_id = char(1) || id WHERE account_id = ?1 AND gone_since IS NOT NULL";
    run_sql(store, sql, account.to_string()).await;
    let sql = "INSERT INTO contact_places (account_id, remote_id, record, position) VALUES (?1, char(1) || 99, '{}', 9)";
    run_sql(store, sql, account.to_string()).await;
    while store.index_waiting().await.unwrap() {}
    assert_eq!(count(places).await.unwrap(), 2);
    assert_eq!(count(people).await.unwrap(), 1);
    // The people went with the address book.
    world.servers[0].delete(&name);
    world.work().await;
    let store = &world.store;
    for waiting in store.waiting_items().await.unwrap() {
        assert!(store.let_item_change_go(waiting.id).await.unwrap());
    }
    while store.index_waiting().await.unwrap() {}
    let count = |sql: &'static str| store.step(move |db| db.count(sql, []));
    assert_eq!(count(places).await.unwrap(), 1);
    assert_eq!(count(people).await.unwrap(), 0);
}

/// The words of a change can be put differently only as long as nobody was asked with them.
#[tokio::test]
async fn a_change_that_has_begun_keeps_its_words() {
    use crate::calendars::rows::ChangeRow;
    let (mut world, _) = one(Kind::Files, "Ann Lee", "ann@example.com").await;
    let open = world.find(0, "Ann Lee").await;
    act(&mut world, &open, renamed(&open, "Ann Fox")).await;
    let asked = only(&world).await;
    for (name, is_asked) in [("Ann Ray", false), ("Ann Poe", true)] {
        if is_asked {
            assert!(world.ask(0, Fate::LostRequest).await);
        }
        let ItemCall::Contact(mut call) = asked.call.clone() else {
            panic!("{asked:?}")
        };
        call.work = renamed(&open, name);
        let call = ItemCall::Contact(call);
        let other = call.clone();
        let id = asked.id.raw();
        let now = world.store.step(move |db| {
            ChangeRow::of(db, id)?.unwrap().set_call(db, &other)?;
            Ok(ChangeRow::of(db, id)?.unwrap().call)
        });
        assert_eq!(now.await.unwrap() == call, !is_asked);
    }
}

/// A deletion of somebody already deleted is what was wished.
#[tokio::test]
async fn deleting_what_is_gone_is_done() {
    let (mut world, name) = one(Kind::Files, "Ann Lee", "ann@example.com").await;
    let open = world.find(0, "Ann Lee").await;
    act(&mut world, &open, deleted(&open)).await;
    assert_eq!(all(&world).await, Vec::<String>::new());
    world.servers[0].delete(&name);
    world.work().await;
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
}

/// Members who were not there when the group was changed are read again.
#[tokio::test]
async fn a_missing_member_is_asked_for() {
    let (mut world, name) = one(Kind::Files, "Ann Lee", "ann@example.com").await;
    let open = world.find(0, "Ann Lee").await;
    let work = ContactWork::CreateGroup {
        key: world.key(),
        name: "board".to_owned(),
        members: vec![Member {
            place: id("main"),
            id: open.record.id.clone(),
            uid: open.record.uid.clone(),
        }],
    };
    act(&mut world, &open, work).await;
    world.servers[0].delete(&name);
    world.work().await;
    let asked = world
        .store
        .contacts_to_read(moment(world.now), 9)
        .await
        .unwrap();
    assert_eq!(asked.len(), 1);
    world.read_whole().await;
    world.check().await;
    assert_eq!(all(&world).await, Vec::<String>::new());
    assert_eq!(world.boards().await, [(0, "board".to_owned(), 0)]);
}

// Address books.

#[tokio::test]
async fn an_address_book_that_is_gone_ends_what_waits_in_it() {
    let mut world = World::new(&[Kind::Names]).await;
    for name in ["Ann Lee", "Ben Lee"] {
        world.servers[0].add(Somebody::new(1, name, &[]));
    }
    world.servers[0].add(Somebody::new(0, "Cat Ode", &[]));
    world.sync().await;
    for (name, is_deletion) in [("Ann Lee", false), ("Ben Lee", true)] {
        let open = world.find(0, name).await;
        let work = if is_deletion {
            deleted(&open)
        } else {
            renamed(&open, "Ann Fox")
        };
        let kept = open.kept.clone();
        world.add(vec![(0, "other", work, kept)], false).await;
    }
    let account = world.accounts[0];
    let list = |names: &[&str]| {
        names
            .iter()
            .map(|name| place_record(name))
            .collect::<Vec<_>>()
    };
    let store = world.store.clone();
    // Some could not be read: then a missing one may be there.
    store
        .put_contact_places(account, list(&["main"]), 1, moment(5))
        .await
        .unwrap();
    assert_eq!(all(&world).await, ["Ann Fox", "Cat Ode"]);
    store
        .put_contact_places(account, list(&["main"]), 0, moment(6))
        .await
        .unwrap();
    world.check().await;
    assert_eq!(all(&world).await, ["Cat Ode"]);
    let waiting = only(&world).await;
    assert_eq!(
        (waiting.state, waiting.problem.as_deref()),
        (ItemState::Failed, Some(PLACE_GONE))
    );
    let row = store.contact_row(waiting.contact.unwrap()).await.unwrap();
    assert_eq!(row.unwrap().name, "Ann Fox");
    assert!(store.let_item_change_go(waiting.id).await.unwrap());
    // One of the same id is another one from now on.
    store
        .put_contact_places(account, list(&["main", "other"]), 0, moment(7))
        .await
        .unwrap();
    assert_eq!(all(&world).await, ["Cat Ode"]);
    while store.drop_left_places().await.unwrap() {}
    let left = store.step(|db| db.count("SELECT count(*) FROM contacts", []));
    assert_eq!(left.await.unwrap(), 1);
    world.sync().await;
    assert_eq!(all(&world).await, ["Ann Lee", "Ben Lee", "Cat Ode"]);
}

/// What may have been done already is asked for to its end, also when its address book went meanwhile.
#[tokio::test]
async fn what_is_on_its_way_is_not_ended_by_a_missing_address_book() {
    let mut world = World::new(&[Kind::Names]).await;
    world.servers[0].add(Somebody::new(1, "Ann Lee", &["ann@example.com"]));
    world.sync().await;
    let open = world.find(0, "Ann Lee").await;
    let work = renamed(&open, "Ann Fox");
    let kept = open.kept.clone();
    world.add(vec![(0, "other", work, kept)], false).await;
    assert!(world.ask(0, Fate::LostAnswer).await);
    let there = vec![place_record("main")];
    let account = world.accounts[0];
    let store = world.store.clone();
    let put = store.put_contact_places(account, there, 0, moment(world.now));
    put.await.unwrap();
    let waiting = only(&world).await;
    assert_eq!((waiting.state, waiting.problem), (ItemState::Ready, None));
    world.work().await;
    assert_eq!(store.waiting_items().await.unwrap(), []);
    assert_eq!(all(&world).await, Vec::<String>::new());
}

/// One that comes back while something still waits in it is the same one.
#[tokio::test]
async fn an_address_book_that_comes_back_is_seen_again() {
    let (mut world, _) = one(Kind::Files, "Ann Lee", "ann@example.com").await;
    let open = world.find(0, "Ann Lee").await;
    act(&mut world, &open, renamed(&open, "Ann Fox")).await;
    let place = open.place;
    world
        .store
        .contact_place_is_gone(place, moment(9))
        .await
        .unwrap();
    assert_eq!(all(&world).await, Vec::<String>::new());
    assert_eq!(world.store.contact_places().await.unwrap(), []);
    let list = vec![place_record("main")];
    let account = world.accounts[0];
    world
        .store
        .put_contact_places(account, list, 0, moment(10))
        .await
        .unwrap();
    world.check().await;
    assert_eq!(world.find(0, "Ann Fox").await.id, open.id);
}

// Accounts and servers.

#[tokio::test]
async fn an_account_with_many_contacts_is_removed_whole() {
    let mut world = World::new(&[Kind::Items, Kind::Names]).await;
    for number in 0..60 {
        for server in &mut world.servers {
            let address = format!("n{number}@example.com");
            server.add(Somebody::new(0, &format!("N{number}"), &[&address]));
        }
    }
    world.sync().await;
    create(&mut world, "Ann Lee", "ann@example.com").await;
    let account = world.accounts[0];
    world
        .store
        .set_removal_pending(account, true)
        .await
        .unwrap();
    world.store.remove_account(account).await.unwrap();
    world.check().await;
    assert_eq!(all(&world).await.len(), 60);
    let left = world.store.step(|db| {
        db.count(
            "SELECT (SELECT count(*) FROM contacts) + (SELECT count(*) FROM contact_index_docsize) \
             + (SELECT count(*) FROM item_changes)",
            [],
        )
    });
    assert_eq!(left.await.unwrap(), 120);
}

/// Another server for contacts: what waits and the stars of this computer are asked about, and the calendars stay as they are.
#[tokio::test]
async fn another_server_asks_about_changes_and_stars() {
    let (mut world, _) = one(Kind::Files, "Ann Lee", "ann@example.com").await;
    let account = world.accounts[0];
    let key = account.to_string();
    let sql = "UPDATE accounts SET provider = 'mail_server', access = 'imap' WHERE id = ?1";
    run_sql(&world.store, sql, key.clone()).await;
    let sql = "INSERT INTO account_dav_servers (account_id, service, address, login, origin, only_public) \
               VALUES (?1, 'contacts', 'https://a.example.com/', 'me', 'typed', 0)";
    run_sql(&world.store, sql, key).await;
    let there = my_mail_model::DavServers {
        calendars: None,
        contacts: Some(
            my_mail_model::DavServer::new(
                "https://b.example.com/",
                "me",
                my_mail_model::DavOrigin::Typed,
            )
            .unwrap(),
        ),
    };
    let open = world.find(0, "Ann Lee").await;
    world.store.set_star_here(open.id, true).await.unwrap();
    for changes in [0, 1] {
        if changes == 1 {
            act(&mut world, &open, renamed(&open, "Ann Fox")).await;
        }
        let refused = world
            .store
            .set_dav_servers(account, there.clone(), false)
            .await;
        let Err(StoreError::MailboxNotDone { losses, .. }) = refused else {
            panic!("{refused:?}")
        };
        assert_eq!((losses.changes, losses.stars), (changes, 1));
    }
    let moved = world
        .store
        .set_dav_servers(account, there, true)
        .await
        .unwrap();
    assert!(moved.contacts && !moved.calendars);
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
    assert_eq!(all(&world).await, Vec::<String>::new());
    assert_eq!(world.store.contact_places().await.unwrap(), []);
}

// Large kept texts.

async fn keep(world: &mut World, name: &str, text: &str) {
    let ContactNews::Contact(mut stored) = world.servers[0].read(name) else {
        panic!("{name} is there")
    };
    stored.kept = Kept::new(text.to_owned());
    let news = vec![ContactNews::Contact(stored)];
    let place = world.store.contact_places().await.unwrap()[0].id;
    let page = super::world::page(news, "d0".to_owned(), false, false);
    let now = world.tick();
    world
        .store
        .apply_contact_page(place, page, now)
        .await
        .unwrap();
}

pub(super) fn break_files(world: &World) {
    let root = world.root.path().join("bodies");
    for directory in std::fs::read_dir(root).unwrap() {
        for file in std::fs::read_dir(directory.unwrap().path()).unwrap() {
            std::fs::write(file.unwrap().path(), "broken").unwrap();
        }
    }
}

fn files(store: &Store) -> usize {
    store.contents().list().unwrap().len()
}

/// A card with a picture: its text is a file, which a change shares, and which goes with the last one that has it.
#[tokio::test]
async fn a_large_text_is_a_file_and_comes_back_as_it_was() {
    let large = "x".repeat(crate::calendars::large::LARGE + 1);
    let (mut world, name) = one(Kind::Files, "Ann Lee", "ann@example.com").await;
    keep(&mut world, &name, &large).await;
    assert_eq!(files(&world.store), 1);
    let open = world.find(0, "Ann Lee").await;
    assert_eq!(open.kept.as_ref().unwrap().as_str(), large);
    act(&mut world, &open, renamed(&open, "Ann Fox")).await;
    keep(&mut world, &name, "small").await;
    world.store.tidy_bodies(None, false).await.unwrap();
    assert_eq!(files(&world.store), 1, "the change still has it");
    let change = only(&world).await.id;
    let now = moment(world.now + 9);
    let asked = world.store.ask_item_change(change, now).await.unwrap();
    assert_eq!(asked.unwrap().kept.unwrap().as_str(), large);
    let store = &world.store;
    store
        .item_change_failed(change, String::new())
        .await
        .unwrap();
    store.let_item_change_go(change).await.unwrap();
    store.tidy_bodies(None, false).await.unwrap();
    assert_eq!(files(store), 0);
}

/// What an earlier change of the user's own came to is as large as the card, and goes when nothing needs it any more.
#[tokio::test]
async fn a_large_answer_to_an_earlier_change_is_a_file_too() {
    let mut world = World::new(&[Kind::Files]).await;
    let mut ann = Somebody::new(0, "Ann Lee", &["ann@example.com"]);
    ann.notes = "n".repeat(crate::calendars::large::LARGE + 1);
    let name = world.servers[0].add(ann);
    world.sync().await;
    let open = world.find(0, "Ann Lee").await;
    act(&mut world, &open, renamed(&open, "Ann Fox")).await;
    act(&mut world, &open, renamed(&open, "Ann Roe")).await;
    act(&mut world, &open, deleted(&open)).await;
    assert!(world.ask(0, Fate::Fine).await);
    let store = world.store.clone();
    store.tidy_bodies(None, false).await.unwrap();
    assert_eq!(files(&store), 2, "what the user saw, and what they wrote");
    world.restart().await;
    assert!(world.ask(0, Fate::Fine).await);
    let store = world.store.clone();
    store.tidy_bodies(None, false).await.unwrap();
    assert_eq!(files(&store), 3);
    world.work().await;
    assert!(!world.servers[0].there.people.contains_key(&name));
    assert_eq!(store.waiting_items().await.unwrap(), []);
    store.tidy_bodies(None, false).await.unwrap();
    assert_eq!(files(&store), 0);
}

/// The file is broken: the contact is read again, and a change that was already asked for is not sent in other words.
#[tokio::test]
async fn a_broken_file_is_read_again() {
    let large = "z".repeat(crate::calendars::large::LARGE + 1);
    for (was_asked, is_done) in [(false, false), (true, false), (true, true)] {
        let (mut world, name) = one(Kind::Files, "Ann Lee", "ann@example.com").await;
        keep(&mut world, &name, &large).await;
        let open = world.find(0, "Ann Lee").await;
        act(&mut world, &open, renamed(&open, "Ann Fox")).await;
        let change = only(&world).await.id;
        let store = world.store.clone();
        if was_asked {
            let now = moment(world.now);
            store.ask_item_change(change, now).await.unwrap().unwrap();
            store
                .item_change_again(change, now, None, false)
                .await
                .unwrap();
        }
        break_files(&world);
        let now = world.tick();
        assert_eq!(store.ask_item_change(change, now).await.unwrap(), None);
        let after = world.open(open.id).await;
        assert!(after.has_to_be_read && after.kept.is_none());
        assert_eq!(store.contacts_to_read(now, 9).await.unwrap().len(), 1);
        if is_done {
            world.servers[0].change(&name, |one| "Ann Fox".clone_into(&mut one.name));
        }
        if was_asked {
            world.read_whole().await;
        } else {
            // The very same text once more says what the user saw.
            keep(&mut world, &name, &large).await;
        }
        assert!(!world.open(open.id).await.has_to_be_read);
        if is_done {
            assert_eq!(store.waiting_items().await.unwrap(), []);
            continue;
        }
        let state = only(&world).await;
        if was_asked {
            assert_eq!(state.state, ItemState::Question);
            assert_eq!(state.problem.as_deref(), Some(crate::FATE_UNKNOWN));
        } else {
            assert_eq!(state.state, ItemState::Ready);
            let asked = store
                .ask_item_change(change, moment(world.now))
                .await
                .unwrap();
            assert!(asked.unwrap().kept.is_some());
        }
    }
}

/// What a call names that is not there is refused, and leaves nothing behind.
#[tokio::test]
async fn a_change_of_nobody_is_refused() {
    let (mut world, _) = one(Kind::Items, "Ann Lee", "ann@example.com").await;
    let nobody: RemoteId = id("nobody");
    let member = Member {
        place: id("main"),
        id: nobody.clone(),
        uid: None,
    };
    let kept = || Some(Kept::new(String::new()));
    let key = world.key();
    for (work, kept) in [
        (ContactWork::Delete { id: nobody.clone() }, kept()),
        (
            ContactWork::Create {
                key,
                card: Box::default(),
                groups: vec![
                    GroupKey::Name("new".to_owned()),
                    GroupKey::Item(nobody.clone()),
                ],
            },
            None,
        ),
        (
            ContactWork::CreateGroup {
                key,
                name: "board".to_owned(),
                members: vec![member],
            },
            None,
        ),
    ] {
        let added = world.add(vec![(0, "main", work, kept)], false).await;
        assert!(!matches!(added, ItemsAdded::Step(_)), "{added:?}");
    }
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
    let rows = world.store.step(|db| {
        db.count(
            "SELECT (SELECT count(*) FROM contacts) + (SELECT count(*) FROM contact_groups) + (SELECT count(*) FROM item_change_links)",
            [],
        )
    });
    assert_eq!(rows.await.unwrap(), 1);
}

/// `Debug` of what is handed out shows nobody.
#[tokio::test]
async fn debug_shows_nobody() {
    let (mut world, name) = one(Kind::Names, "Ann Lee", "ann@example.com").await;
    world.servers[0].regroup(&name, "board", true, true);
    world.sync().await;
    let store = &world.store;
    let list = store.contact_list(ContactsOf::All, ContactOrder::FirstName, 0, 9);
    let groups = store.contact_groups().await.unwrap();
    let open = store
        .open_contact_group(groups[0].id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(open.members.len(), 1);
    let written = std::sync::Arc::default();
    let suggested = store
        .suggest_contacts("ann".to_owned(), written, 9)
        .await
        .unwrap();
    assert_eq!(suggested.len(), 1);
    let all = format!(
        "{:?} {groups:?} {open:?} {suggested:?} {:?} {:?}",
        list.await.unwrap(),
        store.open_person(open.members[0].0).await.unwrap(),
        store.contact_places().await.unwrap(),
    );
    for word in ["Ann", "example.com", "board"] {
        assert!(!all.contains(word), "{word} in {all}");
    }
}

fn noted(open: &OpenContact, notes: &str) -> ContactWork {
    ContactWork::Change {
        id: open.record.id.clone(),
        wish: Box::new(ContactWish {
            notes: Some(notes.to_owned()),
            ..ContactWish::default()
        }),
    }
}

/// Two changes wait, and somebody else writes what only the second is about: the first one's answer doesn't make that seen.
#[tokio::test]
async fn what_others_wrote_behind_a_first_change_is_asked_about() {
    for is_deletion in [false, true] {
        let (mut world, name) = one(Kind::Items, "Ann Lee", "ann@example.com").await;
        let open = world.find(0, "Ann Lee").await;
        act(&mut world, &open, renamed(&open, "Ann Fox")).await;
        let open = world.find(0, "Ann Fox").await;
        let work = if is_deletion {
            deleted(&open)
        } else {
            noted(&open, "mine")
        };
        act(&mut world, &open, work).await;
        world.servers[0].change(&name, |one| "theirs".clone_into(&mut one.notes));
        world.work().await;
        let there = &world.servers[0].there.people[&name];
        assert_eq!(
            (there.name.as_str(), there.notes.as_str()),
            ("Ann Fox", "theirs")
        );
        assert_eq!(only(&world).await.state, ItemState::Question);
    }
}

/// Its address book goes while a change of it is on its way to another one: nothing is left behind that can't be deleted.
#[tokio::test]
async fn a_moved_contact_with_a_begun_change_leaves_cleanly() {
    let mut world = World::new(&[Kind::Names]).await;
    let name = world.servers[0].add(Somebody::new(0, "Ann Lee", &["ann@example.com"]));
    world.sync().await;
    let open = world.find(0, "Ann Lee").await;
    act(&mut world, &open, renamed(&open, "Ann Fox")).await;
    assert!(world.ask(0, Fate::LostRequest).await);
    world.servers[0].change(&name, |one| one.place = 1);
    world.sync().await;
    let store = world.store.clone();
    let left = store.put_contact_places(
        world.accounts[0],
        vec![place_record("main")],
        0,
        moment(world.now),
    );
    left.await.unwrap();
    let mut pieces = 0;
    while store.drop_left_places().await.unwrap() {
        pieces += 1;
        assert!(pieces < 9, "it never ends");
    }
}

/// The user's own note waits, and somebody else's arrives under it, where the user can't see it. They delete the contact, and give their own note up
/// when the server refuses it. The other note is not deleted before they were asked; with nobody else there nothing is asked.
#[tokio::test]
async fn what_arrived_under_a_change_given_up_is_asked_about() {
    for is_there_another in [true, false] {
        for has_new_name in [true, false] {
            let case = format!("another {is_there_another}, a new name {has_new_name}");
            let (mut world, name) = one(Kind::Items, "Ann Lee", "ann@example.com").await;
            let open = world.find(0, "Ann Lee").await;
            act(&mut world, &open, noted(&open, "mine")).await;
            let own = only(&world).await.id;
            world.servers[0].change(&name, |one| {
                if is_there_another {
                    "theirs".clone_into(&mut one.notes);
                }
                if has_new_name {
                    "Ann Fox".clone_into(&mut one.name);
                }
            });
            world.sync().await;
            let shown = if has_new_name { "Ann Fox" } else { "Ann Lee" };
            let open = world.find(0, shown).await;
            assert_eq!(open.record.card.notes, "mine", "{case}");
            act(&mut world, &open, deleted(&open)).await;
            let store = world.store.clone();
            let now = moment(world.tick().unix_millis() + 100);
            store.ask_item_change(own, now).await.unwrap().unwrap();
            store
                .item_change_failed(own, "refused".to_owned())
                .await
                .unwrap();
            assert!(store.let_item_change_go(own).await.unwrap());
            world.work().await;
            let is_left = world.servers[0].there.people.contains_key(&name);
            assert_eq!(is_left, is_there_another, "{case}");
            let waiting = store.waiting_items().await.unwrap();
            assert_eq!(waiting.len(), usize::from(is_there_another), "{case}");
            if let Some(one) = waiting.first() {
                let fields = fields_changed_elsewhere(one.problem.as_deref().unwrap());
                assert_eq!(fields.unwrap(), [ContactField::Notes], "{case}");
            }
        }
    }
}

/// The text the user saw is broken on the disk before their change was asked for, and somebody else writes meanwhile. Nobody can say any more
/// that they didn't touch the same, so nothing is written and the user is asked.
#[tokio::test]
async fn a_change_without_what_was_seen_overwrites_nobody() {
    for kind in [Kind::Files, Kind::Items, Kind::Names] {
        for is_deletion in [false, true] {
            let (mut world, name) = one(kind, "Ann Lee", "ann@example.com").await;
            keep(
                &mut world,
                &name,
                &"x".repeat(crate::calendars::large::LARGE + 1),
            )
            .await;
            let open = world.find(0, "Ann Lee").await;
            let work = if is_deletion {
                deleted(&open)
            } else {
                renamed(&open, "Ann Fox")
            };
            act(&mut world, &open, work).await;
            let before = only(&world).await;
            break_files(&world);
            world.servers[0].change(&name, |one| "Ann Ode".clone_into(&mut one.name));
            world.work().await;
            world.sync().await;
            world.read_whole().await;
            world.work().await;
            let there = &world.servers[0].there.people[&name];
            assert_eq!(there.name, "Ann Ode", "{kind:?} {is_deletion}");
            let state = only(&world).await;
            assert_eq!(state.state, ItemState::Question, "{kind:?} {is_deletion}");
            let fields = fields_changed_elsewhere(state.problem.as_deref().unwrap()).unwrap();
            let expected = if is_deletion {
                Vec::new()
            } else {
                vec![ContactField::Name]
            };
            assert_eq!(fields, expected);
            // "Keep mine": now the user knows what is there.
            let store = world.store.clone();
            let anew = store.replace_item_change(state.id, before.call, None);
            assert!(anew.await.unwrap());
            world.work().await;
            let there = world.servers[0].there.people.get(&name);
            assert_eq!(
                there.map(|one| one.name.as_str()),
                (!is_deletion).then_some("Ann Fox")
            );
            assert_eq!(store.waiting_items().await.unwrap(), []);
        }
    }
}

/// Somebody else wrote the very same: there is nothing to ask about.
#[tokio::test]
async fn a_change_without_what_was_seen_that_is_there_already_is_over() {
    let (mut world, name) = one(Kind::Files, "Ann Lee", "ann@example.com").await;
    keep(
        &mut world,
        &name,
        &"x".repeat(crate::calendars::large::LARGE + 1),
    )
    .await;
    let open = world.find(0, "Ann Lee").await;
    act(&mut world, &open, renamed(&open, "Ann Fox")).await;
    break_files(&world);
    world.servers[0].change(&name, |one| "Ann Fox".clone_into(&mut one.name));
    world.work().await;
    world.sync().await;
    world.read_whole().await;
    world.work().await;
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
    assert_eq!(all(&world).await, ["Ann Fox"]);
}

async fn nobody_for_a_moment(world: &mut World) {
    let place = world.store.contact_places().await.unwrap()[0].id;
    let page = super::world::page(Vec::new(), "d0".to_owned(), true, false);
    let now = world.tick();
    world
        .store
        .apply_contact_page(place, page, now)
        .await
        .unwrap();
}

/// A server says for a moment that it has nobody: what only this computer knows, and what waits, is there again afterwards.
#[tokio::test]
async fn an_empty_list_for_a_moment_costs_nothing() {
    let mut world = World::new(&[Kind::Files]).await;
    for name in ["Ann Lee", "Bea Low"] {
        let address = format!("{}@example.com", &name[..3]);
        world.servers[0].add(Somebody::new(0, name, &[&address]));
    }
    world.sync().await;
    let store = world.store.clone();
    let (ann, bea) = (
        world.find(0, "Ann Lee").await,
        world.find(0, "Bea Low").await,
    );
    store.set_star_here(ann.id, true).await.unwrap();
    let account = world.accounts[0];
    act(&mut world, &bea, renamed(&bea, "Bea Fox")).await;
    nobody_for_a_moment(&mut world).await;
    assert_eq!(store.contact_counts().await.unwrap().favourites, 0);
    let stars = async || store.stars_here(account).await.unwrap();
    assert_eq!(stars().await, 0, "nobody is there to lose one");
    world.anew(0, 0).await;
    world.sync().await;
    world.work().await;
    assert_eq!(all(&world).await, ["Ann Lee", "Bea Fox"]);
    let again = world.find(0, "Ann Lee").await;
    assert_eq!((again.id, again.is_star_here), (ann.id, true));
    assert_eq!(stars().await, 1);
}

/// Whoever is really gone takes the star along: at once when the server says so, and after a while when lists only leave them out.
#[tokio::test]
async fn the_star_of_somebody_who_is_gone_goes_too() {
    let rows = async |world: &World| {
        let rows = world
            .store
            .step(|db| db.count("SELECT count(*) FROM contacts", []));
        rows.await.unwrap()
    };
    for is_said in [true, false] {
        let (mut world, name) = one(Kind::Files, "Ann Lee", "ann@example.com").await;
        let open = world.find(0, "Ann Lee").await;
        world.store.set_star_here(open.id, true).await.unwrap();
        nobody_for_a_moment(&mut world).await;
        assert_eq!(rows(&world).await, 1);
        let place = world.store.contact_places().await.unwrap()[0].id;
        let (news, is_full, later) = if is_said {
            (vec![ContactNews::Removed(id(&name))], false, 0)
        } else {
            (Vec::new(), true, 31 * 24 * 3_600_000)
        };
        let page = super::world::page(news, "d1".to_owned(), is_full, false);
        let now = moment(world.now).unix_millis() + later;
        let now = Timestamp::from_unix_millis(now);
        let applied = world.store.apply_contact_page(place, page, now);
        applied.await.unwrap();
        assert_eq!(rows(&world).await, 0, "{is_said}");
    }
}

/// A server gives somebody another id, and says first that the old one is gone: it is the same contact, and what waits goes on.
#[tokio::test]
async fn an_old_id_that_goes_before_the_new_one_comes_is_the_same_contact() {
    for is_first in [true, false] {
        let (mut world, name) = one(Kind::Files, "Ann Lee", "ann@example.com").await;
        let open = world.find(0, "Ann Lee").await;
        world.store.set_star_here(open.id, true).await.unwrap();
        act(&mut world, &open, renamed(&open, "Ann Fox")).await;
        let ContactNews::Contact(mut stored) = world.servers[0].read(&name) else {
            panic!("{name} is there")
        };
        let to = id("another");
        stored.contact.id = to.clone();
        let moved = ContactNews::Renamed {
            from: id(&name),
            to: to.clone(),
        };
        let mut news = vec![moved, ContactNews::Contact(stored)];
        let gone = ContactNews::Removed(id(&name));
        news.insert(if is_first { 0 } else { 2 }, gone);
        let place = world.store.contact_places().await.unwrap()[0].id;
        let page = super::world::page(news, "d0".to_owned(), false, false);
        let now = world.tick();
        world
            .store
            .apply_contact_page(place, page, now)
            .await
            .unwrap();
        let after = world.find(0, "Ann Fox").await;
        assert_eq!((after.id, &after.record.id), (open.id, &to));
        assert!(after.is_star_here);
        let state = only(&world).await;
        assert_eq!((state.state, state.problem), (ItemState::Ready, None));
    }
}

/// It was asked under the old id first, and the server knew nobody: when it says the new one, the change goes out after all, or is a question
/// when somebody wrote something else meanwhile.
#[tokio::test]
async fn a_change_refused_under_an_old_id_goes_to_the_new_one() {
    for is_changed in [false, true] {
        let (mut world, name) = one(Kind::Files, "Ann Lee", "ann@example.com").await;
        let open = world.find(0, "Ann Lee").await;
        let ContactNews::Contact(mut stored) = world.servers[0].read(&name) else {
            panic!("{name} is there")
        };
        act(&mut world, &open, renamed(&open, "Ann Fox")).await;
        let change = only(&world).await.id;
        let store = world.store.clone();
        let now = world.tick();
        store.ask_item_change(change, now).await.unwrap().unwrap();
        let gone = ItemOutcome::Contact(ContactOutcome::Gone);
        let end = store.item_change_done(change, gone, None, now).await;
        assert_eq!(end.unwrap(), ItemEnd::Failed);
        let to = id("another");
        stored.contact.id = to.clone();
        stored.contact.written_at = Some(now);
        if is_changed {
            "Ann Ode".clone_into(&mut stored.contact.shown_name);
            stored.contact.card.name.family = "Ode".to_owned();
        }
        let from = id(&name);
        let moved = ContactNews::Renamed {
            from,
            to: to.clone(),
        };
        let place = store.contact_places().await.unwrap()[0].id;
        let news = vec![moved, ContactNews::Contact(stored)];
        let page = super::world::page(news, "d0".to_owned(), false, false);
        let applied = store.apply_contact_page(place, page, world.tick());
        applied.await.unwrap();
        let state = only(&world).await;
        let ItemCall::Contact(call) = &state.call else {
            panic!("{:?}", state.call)
        };
        assert_eq!(call.work.seen(), Some(&to));
        if is_changed {
            let fields = fields_changed_elsewhere(state.problem.as_deref().unwrap());
            assert_eq!(fields.unwrap(), [ContactField::Name]);
            assert_eq!(state.state, ItemState::Question);
        } else {
            assert_eq!((state.state, state.problem), (ItemState::Ready, None));
            let asked = store.ask_item_change(change, world.tick()).await.unwrap();
            assert!(asked.unwrap().kept.is_some());
        }
    }
}

/// The server gives the contact another id while a call is out and nobody knows whether it arrived: the change goes on with the new one.
#[tokio::test]
async fn a_change_that_is_out_follows_a_contact_to_its_new_id() {
    let (mut world, name) = one(Kind::Items, "Ann Lee", "ann@example.com").await;
    let open = world.find(0, "Ann Lee").await;
    act(&mut world, &open, renamed(&open, "Ann Fox")).await;
    assert!(world.ask(0, Fate::LostRequest).await);
    let to = world.servers[0].rename(&name);
    world.sync().await;
    world.work().await;
    assert_eq!(world.servers[0].there.people[&to].name, "Ann Fox");
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
    assert_eq!(all(&world).await, ["Ann Fox"]);
}

/// The same for a deletion: whether the list with the new id comes before the call that finds nobody, or after it.
#[tokio::test]
async fn a_deletion_follows_a_contact_to_its_new_id() {
    for (is_out, is_known) in [(true, true), (true, false), (false, true), (false, false)] {
        let (mut world, name) = one(Kind::Items, "Ann Lee", "ann@example.com").await;
        let open = world.find(0, "Ann Lee").await;
        act(&mut world, &open, deleted(&open)).await;
        if is_out {
            assert!(world.ask(0, Fate::LostRequest).await);
        }
        let to = world.servers[0].rename(&name);
        if is_known {
            world.sync().await;
        }
        world.work().await;
        if !is_known {
            let left = only(&world).await;
            assert_eq!(
                (left.state, left.problem.as_deref()),
                (ItemState::Ready, Some(crate::GONE))
            );
            assert_eq!(all(&world).await, Vec::<String>::new());
            world.sync().await;
            assert_eq!(all(&world).await, Vec::<String>::new());
            world.work().await;
        }
        assert!(
            !world.servers[0].there.people.contains_key(&to),
            "{is_out} {is_known}"
        );
        assert_eq!(world.store.waiting_items().await.unwrap(), []);
        world.sync().await;
        assert_eq!(all(&world).await, Vec::<String>::new());
    }
}

/// What somebody else wrote is asked about under the new id too.
#[tokio::test]
async fn a_deletion_that_followed_asks_when_it_says_something_else() {
    let (mut world, name) = one(Kind::Items, "Ann Lee", "ann@example.com").await;
    let open = world.find(0, "Ann Lee").await;
    act(&mut world, &open, deleted(&open)).await;
    let to = world.servers[0].rename(&name);
    world.work().await;
    world.servers[0].change(&to, |one| "theirs".clone_into(&mut one.notes));
    world.sync().await;
    world.work().await;
    assert_eq!(only(&world).await.state, ItemState::Question);
    assert!(world.servers[0].there.people.contains_key(&to));
}

/// Somebody else deleted it as well: that is certain once a list that has to know it names no other id.
#[tokio::test]
async fn a_deletion_of_what_is_gone_ends_after_a_later_list() {
    let (mut world, name) = one(Kind::Items, "Ann Lee", "ann@example.com").await;
    let open = world.find(0, "Ann Lee").await;
    act(&mut world, &open, deleted(&open)).await;
    world.servers[0].delete(&name);
    world.work().await;
    assert_eq!(only(&world).await.problem.as_deref(), Some(crate::GONE));
    world.now += 2 * LATER;
    world.work().await;
    assert_eq!(
        only(&world).await.state,
        ItemState::Ready,
        "no list came since"
    );
    world.sync().await;
    world.now += LATER;
    world.work().await;
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
    assert_eq!(all(&world).await, Vec::<String>::new());
}

/// Who joins or leaves a group is found under the new id, too.
#[tokio::test]
async fn who_joins_or_leaves_a_group_is_followed_to_a_new_id() {
    for joins in [true, false] {
        for is_out in [false, true] {
            let (mut world, name) = one(Kind::Items, "Ann Lee", "ann@example.com").await;
            let board = world.servers[0].add_board("Board");
            if !joins {
                world.servers[0].regroup(&name, &board, true, true);
            }
            world.sync().await;
            world.read_whole().await;
            let open = world.find(0, "Ann Lee").await;
            let ann = Member {
                place: id("main"),
                id: open.record.id.clone(),
                uid: None,
            };
            let members = vec![ann];
            let (join, leave) = if joins {
                (members, Vec::new())
            } else {
                (Vec::new(), members)
            };
            let group = GroupKey::Item(board.parse().unwrap());
            act(
                &mut world,
                &open,
                ContactWork::ChangeMembers { group, join, leave },
            )
            .await;
            if is_out {
                assert!(world.ask(0, Fate::LostRequest).await);
            }
            let to = world.servers[0].rename(&name);
            if is_out {
                world.sync().await;
            }
            world.work().await;
            world.read_whole().await;
            world.sync().await;
            world.work().await;
            let is_in = world.servers[0].there.people[&to].groups.contains(&board);
            assert_eq!(is_in, joins, "{is_out}");
            assert_eq!(world.store.waiting_items().await.unwrap(), []);
        }
    }
}

/// Somebody new joins a group before the server has them: the group is told the name it knows them by.
#[tokio::test]
async fn somebody_new_joins_a_group_by_the_uid_they_get() {
    let mut world = World::new(&[Kind::Files]).await;
    let board = world.servers[0].add_board("Board");
    world.sync().await;
    create(&mut world, "Ann Lee", "ann@example.com").await;
    let ann = Member {
        place: id("main"),
        id: world.find(0, "Ann Lee").await.record.id,
        uid: None,
    };
    let work = ContactWork::ChangeMembers {
        group: GroupKey::Item(id(&board)),
        join: vec![ann],
        leave: Vec::new(),
    };
    world.add(vec![(0, "main", work, None)], false).await;
    assert!(world.ask(0, Fate::Fine).await);
    let left = only(&world).await;
    let ItemCall::Contact(call) = &left.call else {
        panic!("{left:?}");
    };
    let ContactWork::ChangeMembers { join, .. } = &call.work else {
        panic!("{call:?}");
    };
    let there = world.find(0, "Ann Lee").await.record;
    assert!(there.uid.is_some());
    assert_eq!((&join[0].id, &join[0].uid), (&there.id, &there.uid));
}

/// A change without an answer goes on under the contact's new id, and under no other, also when somebody deleted the contact after that.
#[tokio::test]
async fn a_change_without_an_answer_names_only_the_same_contact() {
    for is_deleted in [false, true] {
        let (mut world, name) = one(Kind::Items, "Ann Lee", "ann@example.com").await;
        world.servers[0].add(Somebody::new(0, "Bob Ray", &["bob@example.com"]));
        world.sync().await;
        let open = world.find(0, "Ann Lee").await;
        act(&mut world, &open, renamed(&open, "Ann Fox")).await;
        assert!(world.ask(0, Fate::LostRequest).await);
        let to = world.servers[0].rename(&name);
        world.now += LATER;
        // Nobody is there under the id it was sent with, and then a list says which one it is now.
        assert!(world.ask(0, Fate::Fine).await);
        assert_eq!(only(&world).await.state, ItemState::Failed);
        world.sync().await;
        if is_deleted {
            world.servers[0].delete(&to);
        }
        world.now += LATER;
        // The world itself compares this call with the one before.
        assert!(world.ask(0, Fate::Fine).await);
        let there = &world.servers[0].there.people;
        let bob = there.values().find(|one| one.name == "Bob Ray");
        assert!(bob.is_some_and(|one| one.emails == ["bob@example.com"]));
        assert_eq!(
            there.get(&to).map(|one| &*one.name),
            (!is_deleted).then_some("Ann Fox")
        );
    }
}
