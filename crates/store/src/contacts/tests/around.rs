//! What is known around contacts: which accounts show theirs, where somebody stands in a list, what there was with them lately, and two
//! that become one.

use my_mail_model::{ContactWork, DisplayName, FolderRole, Mailbox, RemoteMessage, Timestamp};

use super::super::*;
use super::cases::{act, deleted, one, renamed, run_sql};
use super::world::{Fate, Kind, Somebody, World};
use crate::testing::{add_folders, add_messages, remote_folder, remote_message};
use crate::{ItemState, ItemsAdded};

async fn names(world: &World, of: ContactsOf) -> Vec<String> {
    let rows = world
        .store
        .contact_list(of, ContactOrder::FirstName, 0, 100)
        .await
        .unwrap();
    rows.into_iter().map(|row| row.name).collect()
}

#[tokio::test]
async fn an_account_that_is_switched_off_is_nowhere_and_still_sends_what_waits() {
    let mut world = World::new(&[Kind::Items, Kind::Names]).await;
    for (server, name) in [(0, "Ann Lee"), (1, "Ann Lee"), (1, "Sam Berg")] {
        let mut one = Somebody::new(0, name, &[&format!("{name}@example.com").replace(' ', "")]);
        if server == 1 {
            one.groups.insert("board".to_owned());
        }
        world.servers[server].add(one);
    }
    world.sync().await;
    let sam = world.find(1, "Sam Berg").await;
    let work = renamed(&sam, "Sam Bergmann");
    let added = world.add(vec![(1, "main", work, sam.kept)], false).await;
    assert!(matches!(added, ItemsAdded::Step(_)));
    let [first, second] = [world.accounts[0], world.accounts[1]];
    let store = world.store.clone();
    assert!(store.contact_accounts().await.unwrap().is_empty());

    store.set_contacts_shown(second, false).await.unwrap();
    world.check().await;
    assert_eq!(names(&world, ContactsOf::All).await, ["Ann Lee"]);
    assert_eq!(world.everybody(1).await, []);
    assert_eq!(store.contact_groups().await.unwrap(), []);
    let found = store.suggest_contacts("sam".to_owned(), std::sync::Arc::default(), 9);
    assert_eq!(found.await.unwrap(), []);
    store.ask_for_contacts_later(first, true).await.unwrap();
    let said = store.contact_accounts().await.unwrap();
    let later = ContactAccount {
        is_shown: true,
        is_asked_later: true,
    };
    let off = ContactAccount {
        is_shown: false,
        is_asked_later: false,
    };
    assert_eq!((said[&first], said[&second]), (later, off));

    // What the server says meanwhile is kept, and is there when it is switched on.
    world.servers[1].add(Somebody::new(0, "Zoe Ray", &["zoe@example.com"]));
    world.sync().await;
    world.work().await;
    assert_eq!(names(&world, ContactsOf::All).await, ["Ann Lee"]);
    world.restart().await;
    assert_eq!(names(&world, ContactsOf::All).await, ["Ann Lee"]);
    let store = &world.store;
    store.set_contacts_shown(second, true).await.unwrap();
    store.ask_for_contacts_later(first, false).await.unwrap();
    let said = store.contact_accounts().await.unwrap();
    assert_eq!(said[&first], ContactAccount::default());
    world.check().await;
    let there = names(&world, ContactsOf::Account(second)).await;
    assert_eq!(there, ["Ann Lee", "Sam Bergmann", "Zoe Ray"]);
    assert_eq!(world.store.contact_groups().await.unwrap().len(), 1);
}

/// The contact that stands for the person this one belongs to.
async fn lead(store: &crate::Store, contact: my_mail_model::ContactId) -> i64 {
    let sql = "SELECT person FROM contacts WHERE id = ?1";
    let found = store.step(move |db| db.first(sql, [contact.raw()], |row| row.get(0)));
    found.await.unwrap().unwrap()
}

#[tokio::test]
async fn a_place_in_a_list_is_that_of_its_row() {
    let mut world = World::new(&[Kind::Items, Kind::Names]).await;
    for number in 0..30 {
        let name = ["Émile Berg", "emile Annis", "Zoe Berg", "9 Lives", "Sam"][number % 5];
        let address = format!("n{}@example.com", number % 20);
        let mut one = Somebody::new(0, name, &[&address]);
        one.star = number < 15 && number.is_multiple_of(4);
        world.servers[number / 15].add(one);
    }
    world.sync().await;
    let store = &world.store;
    let lists = [
        ContactsOf::All,
        ContactsOf::Favourites,
        ContactsOf::Account(world.accounts[1]),
    ];
    for order in [ContactOrder::FirstName, ContactOrder::LastName] {
        for of in lists {
            let rows = store.contact_list(of, order, 0, 100).await.unwrap();
            assert_ne!(rows, []);
            for (at, row) in (0_u32..).zip(&rows) {
                let place = store.contact_position(row.contact, of, order).await;
                assert_eq!(place.unwrap(), Some(at), "{of:?} {order:?}");
            }
            for account in 0..2 {
                for contact in world.everybody(account).await {
                    let row = match of {
                        ContactsOf::All | ContactsOf::Favourites => lead(store, contact).await,
                        _ => contact.raw(),
                    };
                    let expected = (0..).zip(&rows).find(|(_, one)| one.contact.raw() == row);
                    let place = store.contact_position(contact, of, order).await.unwrap();
                    assert_eq!(place, expected.map(|(at, _)| at), "{of:?} {contact:?}");
                }
            }
        }
    }
}

fn from(server_id: &str, at: i64, address: &str) -> RemoteMessage {
    RemoteMessage {
        from: Some(Mailbox {
            name: DisplayName::new("Somebody"),
            address: my_mail_model::ClaimedAddress::new(address),
        }),
        ..remote_message(server_id, at)
    }
}

/// Mail from Ann, to her and beside her, in every kind of folder.
async fn put_mail(store: &crate::Store, account: my_mail_model::AccountId) {
    let roles = [
        ("inbox", FolderRole::Inbox),
        ("own", FolderRole::Regular),
        ("sent", FolderRole::SentItems),
        ("junk", FolderRole::JunkEmail),
        ("drafts", FolderRole::Drafts),
    ];
    let put = move |connection: &mut rusqlite::Connection| {
        let folders = roles.map(|(name, role)| remote_folder(name, role));
        let ids = add_folders(connection, account, folders.to_vec());
        let mail = |name: &str, at: i64, who: &str| from(name, at, who);
        let mut sent = mail("to-ann", 50, "me@example.com");
        // Once in each list.
        sent.to = vec![crate::testing::person("Ann"), crate::testing::person("Ann")];
        let mut other = mail("to-sam", 60, "me@example.com");
        other.to = vec![crate::testing::person("Sam")];
        let draft = RemoteMessage {
            draft: true,
            ..mail("draft", 90, "ann@example.com")
        };
        for (folder, messages) in [
            (
                0,
                vec![
                    mail("one", 10, "Ann@Example.com"),
                    mail("sam", 70, "sam@example.com"),
                ],
            ),
            (
                1,
                vec![
                    mail("two", 30, "ann@example.org"),
                    mail("three", 30, "ann@example.com"),
                ],
            ),
            (2, vec![sent, other]),
            (3, vec![mail("junk", 5, "ann@example.com")]),
            (4, vec![draft]),
        ] {
            add_messages(connection, ids[folder], messages);
        }
    };
    store
        .call(move |connection, _| {
            put(connection);
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn what_there_was_lately_is_theirs_alone_and_the_latest_first() {
    let world = World::new(&[Kind::Names]).await;
    let account = world.accounts[0];
    let store = &world.store;
    put_mail(store, account).await;
    let addresses = vec![
        "ANN@example.com".to_owned(),
        "ann@example.org".to_owned(),
        "ann@example.org ".to_owned(),
        String::new(),
    ];
    let at = Timestamp::from_unix_millis;
    let lately = store
        .lately_with(addresses.clone(), at(100), 3)
        .await
        .unwrap();
    let said: Vec<_> = lately
        .messages
        .iter()
        .map(|one| (one.subject.as_str(), one.at, one.is_sent))
        .collect();
    assert_eq!(said.len(), 3);
    assert_eq!(said[0], ("Subject to-ann", at(50), true));
    let mut both = [said[1].0, said[2].0];
    both.sort_unstable();
    assert_eq!(both, ["Subject three", "Subject two"]);
    assert_eq!(lately.first_mail, Some(at(10)));
    assert!(lately.files.is_empty() && lately.meetings.is_empty() && lately.next.is_none());
    assert!(!format!("{lately:?}").contains("three"));

    let sql = "UPDATE messages SET has_attachments = 1 WHERE subject = ?1";
    run_sql(store, sql, "Subject one".to_owned()).await;
    let body = "INSERT INTO message_bodies (message_id, revision, kind, content, reply_to, bcc, used_at) \
                SELECT id, 1, 0, zeroblob(32), '[]', '[]', 5 FROM messages WHERE subject = ?1";
    let content = "INSERT INTO contents SELECT zeroblob(32), 0 WHERE ?1 = ''";
    run_sql(store, content, String::new()).await;
    run_sql(store, body, "Subject one".to_owned()).await;
    for (position, name, is_inline, kind) in [
        (0, "plan.pdf", 0, 0),
        (1, "logo.png", 1, 0),
        (2, "mail", 0, 1),
        (3, "b.txt", 0, 0),
    ] {
        store
            .step(move |db| {
                db.run(
                    "INSERT INTO message_attachments (message_id, position, server_id, name, file_name, media_type, is_inline, kind, size) \
                     SELECT id, ?1, ?2, ?2, ?2, 'x/y', ?3, ?4, 5 FROM messages WHERE subject = 'Subject one'",
                    rusqlite::params![position, name, is_inline, kind],
                )
            })
            .await
            .unwrap();
    }
    let lately = store.lately_with(addresses, at(100), 9).await.unwrap();
    let files: Vec<_> = lately.files.iter().map(|one| one.name.as_str()).collect();
    assert_eq!(files, ["plan.pdf", "b.txt"]);
    let nobody = store.lately_with(vec![String::new()], at(100), 9).await;
    assert_eq!(nobody.unwrap(), Lately::default());

    store.set_removal_pending(account, true).await.unwrap();
    let ann = vec!["ann@example.com".to_owned()];
    let gone = store.lately_with(ann, at(100), 9).await.unwrap();
    assert_eq!(gone, Lately::default());
}

/// "Make them one": the one that goes is not deleted before the other says what it said, and stays when that is let go of.
#[tokio::test]
async fn of_two_that_become_one_the_other_goes_last() {
    for is_refused in [false, true] {
        let (mut world, _) = one(Kind::Files, "Ann Lee", "ann@example.com").await;
        let twin = world.servers[0].add(Somebody::new(0, "Ann L", &["ann@example.org"]));
        world.sync().await;
        let stays = world.find(0, "Ann Lee").await;
        let goes = world.find(0, "Ann L").await;
        let step = vec![
            (0, "main", renamed(&stays, "Ann Fox"), stays.kept.clone()),
            (0, "main", deleted(&goes), goes.kept.clone()),
        ];
        assert!(matches!(world.add(step, false).await, ItemsAdded::Step(_)));
        let now = world.tick();
        let due = world.store.contact_changes_to_ask(now).await.unwrap();
        assert_eq!(due.len(), 1);
        let fate = if is_refused {
            Fate::Refused
        } else {
            Fate::Fine
        };
        world.ask(0, fate).await;
        assert!(world.servers[0].there.people.contains_key(&twin));
        if is_refused {
            let waiting = world.store.waiting_items().await.unwrap();
            let stopped = waiting.iter().find(|one| one.state == ItemState::Failed);
            let stopped = stopped.unwrap();
            assert_eq!(stopped.needed_by.len(), 1);
            assert!(world.store.let_item_change_go(stopped.id).await.unwrap());
        }
        world.work().await;
        assert_eq!(world.store.waiting_items().await.unwrap(), []);
        let is_there = world.servers[0].there.people.contains_key(&twin);
        assert_eq!(is_there, is_refused);
        world.check().await;
    }
}

/// What a question compares: the server's word stands beside what the user wishes.
#[tokio::test]
async fn what_the_server_says_is_known_beside_what_waits() {
    let (mut world, _) = one(Kind::Files, "Ann Lee", "ann@example.com").await;
    let ann = world.find(0, "Ann Lee").await;
    act(&mut world, &ann, renamed(&ann, "Ann Fox")).await;
    let shown = world.open(ann.id).await;
    assert_eq!(shown.record.card.name.full(), "Ann Fox");
    let there = world.store.contact_at_server(ann.id).await.unwrap();
    assert_eq!(there.unwrap().card.name.full(), "Ann Lee");
}

/// Two steps that have nothing to do with each other do not wait.
#[tokio::test]
async fn a_deletion_of_somebody_else_waits_for_nobody() {
    let (mut world, _) = one(Kind::Files, "Ann Lee", "ann@example.com").await;
    world.servers[0].add(Somebody::new(0, "Sam Berg", &["sam@example.com"]));
    world.sync().await;
    let [ann, sam] = [
        world.find(0, "Ann Lee").await,
        world.find(0, "Sam Berg").await,
    ];
    act(&mut world, &ann, renamed(&ann, "Ann Fox")).await;
    act(&mut world, &sam, deleted(&sam)).await;
    let now = world.tick();
    let due = world.store.contact_changes_to_ask(now).await.unwrap();
    assert_eq!(due.len(), 2);
    assert!(matches!(
        &due[1].call,
        crate::ItemCall::Contact(call) if matches!(call.work, ContactWork::Delete { .. })
    ));
}
