//! Contacts, the directory and rules against the whole fake mailbox: what one call changes, the next one sees.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use common::fake::{AddressBook, FakeGraph, FakeTokens, MAIN_FOLDER, Rules, Trouble};
use my_mail_graph::{
    CalendarDate, ContactCard, ContactChange, ContactField, ContactId, ContactOutcome,
    ContactPlace, ContactRecord, ErrorKind, FolderId, GraphClient, Mailbox, PostalAddress,
    RuleAction, RuleId, RuleLock, RuleOutcome, RuleTest, RuleWish, TransactionId, WishedAction,
};
use serde_json::{Value, json};

const MAIN: ContactPlace = ContactPlace::Main;

type Client = GraphClient<Arc<FakeTokens>>;

async fn start() -> (FakeGraph, Client) {
    let fake = FakeGraph::start().await;
    let _: &mut AddressBook = fake.mailbox().contacts();
    let _: &mut Rules = fake.mailbox().rules();
    let client = GraphClient::new(fake.config(), Arc::new(FakeTokens::default())).unwrap();
    (fake, client)
}

fn lena() -> Value {
    json!({
        "givenName": "Lena", "surname": "Fischer", "mobilePhone": "+49 30 5550 0142",
        "categories": ["Platform team"], "hiddenPicture": "FAKE", "hiddenFax": "1",
        "emailAddresses": [{"name": "Lena Fischer", "address": "lena.fischer@example.com"}]
    })
}

fn mateo() -> ContactCard {
    ContactCard {
        given_name: "Mateo".to_owned(),
        surname: "Ortiz".to_owned(),
        display_name: "Mateo Ortiz".to_owned(),
        birthday: CalendarDate::new(1984, 2, 29),
        notes: "Two\nlines".to_owned(),
        home_phones: vec!["1".to_owned(), "2".to_owned()],
        home_address: PostalAddress {
            city: "Lisbon".to_owned(),
            ..PostalAddress::default()
        },
        emails: vec![Mailbox {
            name: "Mateo Ortiz".to_owned(),
            address: "mateo.ortiz@example.net".to_owned(),
        }],
        ..ContactCard::default()
    }
}

async fn contact(client: &Client, id: &str) -> ContactRecord {
    let id = ContactId::from_stored(id).unwrap();
    client.contact(&MAIN, &id).await.unwrap().unwrap()
}

fn apply(book: &mut BTreeMap<String, ContactRecord>, changes: Vec<ContactChange>) {
    for change in changes {
        match change {
            ContactChange::Upsert(record) => {
                book.insert(record.id.as_str().to_owned(), *record);
            }
            ContactChange::Removed { id, .. } => {
                book.remove(id.as_str());
            }
            ContactChange::Incomplete(id) => panic!("{id:?} was not filled"),
            ContactChange::Unreadable { id } => panic!("{id:?} made no sense"),
        }
    }
}

#[tokio::test]
async fn an_address_book_stays_the_same_as_at_the_server() {
    let (fake, client) = start().await;
    assert_eq!(client.main_contact_folder().await.unwrap(), None);
    let ids: Vec<String> = (0..9)
        .map(|at| {
            let person = json!({"givenName": format!("Person {at}")});
            fake.mailbox().contacts().put(MAIN_FOLDER, &person)
        })
        .collect();
    fake.mailbox()
        .contacts()
        .add_folder("friends", "Friends", MAIN_FOLDER);
    fake.mailbox()
        .contacts()
        .add_folder("rowing", "Rowing", "friends");
    fake.mailbox().page = 4;
    let folders = client.contact_folders().await.unwrap();
    assert_eq!(
        folders
            .iter()
            .map(|folder| &*folder.name)
            .collect::<Vec<_>>(),
        ["Friends", "Rowing"]
    );
    let main = client.main_contact_folder().await.unwrap().unwrap();
    let round = client.contact_round(&main, None).await.unwrap();
    let mut book = BTreeMap::new();
    apply(&mut book, round.changes);
    assert_eq!(book.len(), 9);
    let first = client.contact_round(&folders[0].id, None).await.unwrap();
    assert_eq!(first.changes, []);

    {
        let mut mailbox = fake.mailbox();
        let contacts = mailbox.contacts();
        contacts.change_elsewhere(&ids[0], &json!({"jobTitle": "CTO"}));
        contacts.remove(&ids[1]);
        contacts.move_to(&ids[2], "friends");
        contacts.put(MAIN_FOLDER, &lena());
    }
    let next = client
        .contact_round(&main, Some(&round.delta_link))
        .await
        .unwrap();
    apply(&mut book, next.changes);
    assert_eq!(book.len(), 8);
    // The changed one came with its job alone, and is known in full.
    assert_eq!(book[&ids[0]].card.given_name, "Person 0");
    assert_eq!(book[&ids[0]].card.job_title, "CTO");
    let moved = client
        .contact_round(&folders[0].id, Some(&first.delta_link))
        .await
        .unwrap();
    assert_eq!(moved.changes.len(), 1);
    assert_eq!(moved.changes[0].id().unwrap().as_str(), ids[2]);

    fake.mailbox().contacts().expire();
    let error = client
        .contact_round(&main, Some(&next.delta_link))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::DeltaExpired);
    let again = client.contact_round(&main, None).await.unwrap();
    let mut whole = BTreeMap::new();
    apply(&mut whole, again.changes);
    assert_eq!(whole, book);
}

#[tokio::test]
async fn a_contact_is_made_once_whatever_becomes_of_the_answer() {
    let (fake, client) = start().await;
    for trouble in [
        Trouble::DoneButFailed,
        Trouble::Refused(503, "ErrorServerBusy"),
    ] {
        fake.mailbox().write_fails("/contacts", 1, trouble);
        let name = TransactionId::random().unwrap();
        let before = fake.mailbox().contacts().count();
        let error = client
            .create_contact(&MAIN, &mateo(), &name)
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
        let there = client.settle_new_contact(&MAIN, &name).await.unwrap();
        let there = match there {
            Some(there) => there,
            None => client.create_contact(&MAIN, &mateo(), &name).await.unwrap(),
        };
        assert_eq!(fake.mailbox().contacts().count(), before + 1);
        assert_eq!(there.card, mateo());
        assert_eq!(there.in_part, []);
    }
}

#[tokio::test]
async fn a_change_leaves_everything_else_alone() {
    let (fake, client) = start().await;
    let id = fake.mailbox().contacts().put(MAIN_FOLDER, &lena());
    let known = contact(&client, &id).await;
    assert_eq!(known.card.display_name, "Lena Fischer");
    let changes = json!({"jobTitle": "CTO", "categories": ["Platform team", "Board"]});
    fake.mailbox().contacts().change_elsewhere(&id, &changes);
    let mut wanted = known.card.clone();
    wanted.surname = "Falk".to_owned();
    wanted.groups.clear();
    // Done, and nobody said so: asked for again, it is done.
    fake.mailbox()
        .write_fails("PATCH", 1, Trouble::DoneButFailed);
    let error = client
        .change_contact(&MAIN, &known, &wanted)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    let outcome = client.change_contact(&MAIN, &known, &wanted).await.unwrap();
    let ContactOutcome::Changed(now) = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(now.card.display_name, "Lena Falk");
    assert_eq!(now.card.groups, ["Board"]);
    assert_eq!(now.card.job_title, "CTO");
    {
        let mut mailbox = fake.mailbox();
        assert_eq!(mailbox.contacts().property(&id, "hiddenPicture"), "FAKE");
        assert_eq!(mailbox.contacts().property(&id, "hiddenFax"), "1");
        mailbox
            .contacts()
            .change_elsewhere(&id, &json!({"mobilePhone": "2"}));
    }
    // A name of its own is not made anew from its parts.
    let mut wanted = now.card.clone();
    wanted.display_name = "Boss".to_owned();
    client.change_contact(&MAIN, &now, &wanted).await.unwrap();
    let boss = contact(&client, &id).await;
    let mut wanted = boss.card.clone();
    wanted.given_name = "Leni".to_owned();
    client.change_contact(&MAIN, &boss, &wanted).await.unwrap();
    assert_eq!(
        fake.mailbox().contacts().property(&id, "displayName"),
        "Boss"
    );

    let mut wanted = now.card.clone();
    wanted.mobile_phone = "3".to_owned();
    let outcome = client.change_contact(&MAIN, &now, &wanted).await.unwrap();
    assert!(matches!(
        outcome,
        ContactOutcome::ChangedElsewhere { fields, .. } if fields == [ContactField::MobilePhone]
    ));
    client.delete_contact(&MAIN, &now.id).await.unwrap();
    client.delete_contact(&MAIN, &now.id).await.unwrap();
    let outcome = client.change_contact(&MAIN, &now, &wanted).await.unwrap();
    assert_eq!(outcome, ContactOutcome::Gone);
}

#[tokio::test]
async fn the_directory_answers_by_name_and_address() {
    let (fake, client) = start().await;
    for (name, mail) in [
        ("Lena Fischer", json!("lena.fischer@example.com")),
        ("Priya Raman", json!("priya.raman@example.com")),
        ("Fischer Printer", Value::Null),
    ] {
        let person = json!({"displayName": name, "mail": mail});
        fake.mailbox().directory().push(person);
    }
    let names = async |query: &str| {
        let found = client.search_directory(query, 25).await.unwrap();
        assert!(!found.is_cut);
        found
            .people
            .into_iter()
            .map(|person| person.mailbox.name)
            .collect::<Vec<_>>()
    };
    assert_eq!(names("fisch le").await, ["Lena Fischer"]);
    assert_eq!(names("priya.r").await, ["Priya Raman"]);
    assert_eq!(names("nobody").await, Vec::<String>::new());
    assert!(client.search_directory("fischer", 1).await.unwrap().is_cut);
}

fn wish(name: &str, words: &[&str], folder: &str) -> RuleWish {
    let words = words.iter().map(|word| (*word).to_owned()).collect();
    RuleWish {
        name: name.to_owned(),
        tests: vec![RuleTest::SubjectHas(words), RuleTest::WithFiles],
        one_is_enough: false,
        exceptions: vec![],
        actions: vec![WishedAction::Do(RuleAction::MoveTo(
            FolderId::from_stored(folder).unwrap(),
        ))],
        stops: true,
    }
}

#[tokio::test]
async fn rules_are_made_changed_ordered_and_deleted() {
    let (fake, client) = start().await;
    fake.mailbox().add_folder("travel", "root");
    let forwards = json!({"displayName": "Away", "sequence": 1, "actions":
        {"redirectTo": [{"emailAddress": {"address": "x@example.org"}}]}});
    let away = fake.mailbox().rules().put(&forwards);
    let draft = wish("Travel", &["booking", "Ticket"], "travel")
        .for_microsoft()
        .unwrap();

    let before: Vec<RuleId> = client
        .rules()
        .await
        .unwrap()
        .into_iter()
        .map(|rule| rule.id)
        .collect();
    fake.mailbox()
        .write_fails("messageRules", 1, Trouble::DoneButFailed);
    let error = client.create_rule(&draft, 2).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    let travel = client
        .settle_new_rule(&draft, &before)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fake.mailbox().rules().count(), 2);

    // What it said before is replaced, not added to.
    let mut new = RuleWish::of(&travel).unwrap();
    new.tests.truncate(1);
    new.actions = vec![WishedAction::Do(RuleAction::MarkRead)];
    let new = new.for_microsoft().unwrap();
    let outcome = client.change_rule(&travel, &new).await.unwrap();
    let RuleOutcome::Changed(travel) = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(
        (travel.tests.len(), &travel.actions[..]),
        (1, &[RuleAction::MarkRead][..])
    );

    let order = [travel.id.clone(), RuleId::from_stored(&away).unwrap()];
    let rules = client.order_rules(&order).await.unwrap();
    assert_eq!(
        rules.iter().map(|rule| &rule.id).collect::<Vec<_>>(),
        order.iter().collect::<Vec<_>>()
    );
    assert_eq!(rules[1].lock(), Some(RuleLock::Forwards));
    let outcome = client.switch_rule(&rules[1], false).await.unwrap();
    assert!(matches!(outcome, RuleOutcome::Changed(rule) if !rule.is_on));

    let changes = json!({"conditions": {"sentToMe": true}});
    fake.mailbox()
        .rules()
        .change_elsewhere(travel.id.as_str(), &changes);
    let outcome = client.change_rule(&travel, &draft).await.unwrap();
    let RuleOutcome::ChangedElsewhere(now) = outcome else {
        panic!("{outcome:?}")
    };
    // Nor is it deleted before somebody saw what it says now.
    let outcome = client.delete_rule(&travel).await.unwrap();
    assert!(matches!(outcome, RuleOutcome::ChangedElsewhere(_)));
    assert_eq!(client.delete_rule(&now).await.unwrap(), RuleOutcome::Gone);
    fake.mailbox().rules().remove(&away);
    client.delete_rule(&rules[1]).await.unwrap();
    assert_eq!(client.rules().await.unwrap(), []);
}

#[tokio::test]
async fn a_rule_whose_folder_is_gone_says_so() {
    let (fake, client) = start().await;
    fake.mailbox().add_folder("travel", "root");
    let draft = wish("Travel", &["booking"], "travel")
        .for_microsoft()
        .unwrap();
    assert!(!client.create_rule(&draft, 1).await.unwrap().has_error);
    fake.mailbox().remove_folder("travel");
    let rules = client.rules().await.unwrap();
    assert!(rules[0].has_error);
    let lost = client
        .lost_rule_folders(&rules, &HashSet::new())
        .await
        .unwrap();
    assert_eq!(lost.len(), 1);
}

// ----- The same rules in the one form for every provider -----

use my_mail_model::{Rule, RuleAction as Action, RuleLock as Lock, RuleTest as Test, ServerId};
use my_mail_provider::{Client as AnyClient, RuleOutcome as Outcome};
use my_mail_store::ServerRule;

fn for_subject(words: &[&str], folder: &str) -> Rule<ServerId> {
    Rule {
        name: "Travel".to_owned(),
        tests: words
            .iter()
            .map(|word| Test::SubjectHas(vec![(*word).to_owned()]))
            .collect(),
        one_is_enough: true,
        exceptions: Vec::new(),
        actions: vec![Action::MoveTo(folder.parse().unwrap())],
        stops: false,
    }
}

fn done(outcome: Outcome) -> ServerRule {
    match outcome {
        Outcome::Done(rule) => *rule,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_rule_of_the_editor_runs_at_microsoft() {
    let (fake, client) = start().await;
    fake.mailbox().add_folder("travel", "top");
    let client = AnyClient::from(client);
    let rules = client.rules().unwrap();
    let known = HashSet::from(["travel".parse().unwrap()]);
    let wanted = for_subject(&["Booking", "Ticket"], "travel");
    let made = done(rules.create(&wanted, &[], false).await.unwrap());
    // Two lines became one at Microsoft, whose words come back in capitals: it is the same rule.
    assert_eq!(made.rule.tests.len(), 1);
    assert!(made.is_on && !made.is_broken && made.lock.is_none());
    // Nobody heard of it, and it is asked for again: with what was there before, it is found.
    let again = done(rules.create(&wanted, &[], true).await.unwrap());
    assert_eq!(
        (again.id, fake.mailbox().rules().count()),
        (made.id.clone(), 1)
    );
    // With its id among those there were, it is another one's, and a second is made.
    let second = rules.create(&wanted, std::slice::from_ref(&made.id), true);
    let second = done(second.await.unwrap());
    assert_eq!(fake.mailbox().rules().count(), 2);
    let ids =
        |rules: Vec<ServerRule>| -> Vec<String> { rules.into_iter().map(|rule| rule.id).collect() };
    rules
        .order(&[second.id.clone(), made.id.clone()])
        .await
        .unwrap();
    assert_eq!(
        ids(rules.list(&known).await.unwrap()),
        [second.id.clone(), made.id.clone()]
    );

    let other = for_subject(&["Boarding"], "travel");
    let changed = done(rules.change(&made.id, &made.said, &other).await.unwrap());
    assert_eq!(changed.id, made.id);
    // Asked again with what was seen before: it says what is wanted already.
    let again = rules.change(&made.id, &made.said, &other).await.unwrap();
    assert_eq!(done(again).said, changed.said);
    // Somebody changes it in Outlook: it is not written over, not switched on, but switched off.
    fake.mailbox().rules().change_elsewhere(
        &made.id,
        &json!({"displayName": "Mine", "actions": {"delete": true}}),
    );
    let outcome = rules
        .change(&made.id, &changed.said, &wanted)
        .await
        .unwrap();
    assert!(matches!(outcome, Outcome::ChangedElsewhere(rule) if rule.name == "Mine"));
    let outcome = rules.switch(&made.id, &changed.said, true).await.unwrap();
    assert!(matches!(outcome, Outcome::ChangedElsewhere(_)));
    // Nor deleted, as nobody saw what it says now.
    let outcome = rules.delete(&made.id, &changed.said, None).await.unwrap();
    assert!(matches!(outcome, Outcome::ChangedElsewhere(rule) if rule.name == "Mine"));
    assert_eq!(fake.mailbox().rules().count(), 2);
    let off = done(rules.switch(&made.id, &changed.said, false).await.unwrap());
    assert!(!off.is_on);
    fake.mailbox().rules().remove(&made.id);
    for outcome in [
        rules.change(&made.id, &off.said, &wanted).await,
        rules.switch(&made.id, &off.said, true).await,
    ] {
        assert_eq!(outcome.unwrap(), Outcome::Gone);
    }
    for rule in [&made, &second] {
        let deleted = rules.delete(&rule.id, &rule.said, Some(true)).await;
        assert_eq!(deleted.unwrap(), Outcome::Gone);
    }
    assert_eq!(fake.mailbox().rules().count(), 0);
}

#[tokio::test]
async fn what_my_mail_has_no_words_for_is_locked_and_kept() {
    let (fake, client) = start().await;
    let client = AnyClient::from(client);
    let rules = client.rules().unwrap();
    let forward = json!({"forwardTo": [{"emailAddress": {"address": "eve@example.net"}}]});
    let put = |rule: Value| fake.mailbox().rules().put(&rule);
    put(json!({"displayName": "On", "actions": forward}));
    put(json!({"displayName": "Gone", "actions": {"permanentDelete": true}}));
    put(json!({"displayName": "Else", "actions": {"somethingNew": true}}));
    put(json!({"displayName": "Lost", "actions": {"moveToFolder": "nowhere"}}));
    let fixed =
        put(json!({"displayName": "Fixed", "isReadOnly": true, "actions": {"delete": true}}));
    let listed = rules.list(&HashSet::new()).await.unwrap();
    let locks: Vec<_> = listed.iter().map(|rule| rule.lock).collect();
    assert_eq!(
        locks,
        [
            Some(Lock::Forwards),
            Some(Lock::DeletesForGood),
            Some(Lock::Unknown),
            None,
            Some(Lock::ReadOnly),
        ]
    );
    assert!(listed[3].is_broken && listed[3].is_folder_gone);
    // One that sends mail on can be stopped, and says whom it sends it to when it is compared.
    let on = &listed[0];
    assert!(on.said.contains("eve@example.net") && !format!("{on:?}").contains("eve@"));
    assert!(!done(rules.switch(&on.id, &on.said, false).await.unwrap()).is_on);
    let error = rules
        .delete(&fixed, &listed[4].said, None)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), my_mail_provider::ErrorKind::Other);
    let wanted = for_subject(&["x"], "inbox");
    let change = rules.change(&on.id, &on.said, &wanted).await;
    assert!(change.is_err());
    assert_eq!(fake.mailbox().rules().count(), 5);
}
