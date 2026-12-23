//! Live tests of contacts, the directory and rules against the real Microsoft Graph with the test accounts (the
//! `testing` skill). `#[ignore]`d, and run only with `MY_MAIL_LIVE=1`:
//!
//! ```text
//! MY_MAIL_LIVE=1 cargo test -p my-mail-graph --test live_people -- --ignored --test-threads=1 --nocapture
//! ```
//!
//! Contacts and the directory need `CONTACTS_PERMISSION` and `DIRECTORY_PERMISSION`, which the test accounts must
//! have agreed to; without them that part says so and fails. Everything made is named `my-mail live test …` and
//! deleted at the end; what a crashed run left is deleted first.
//!
//! **Changing a rule may remove rules Outlook has switched off** (`rules/mod.rs`): for test accounts only.
//! What Microsoft's pages leave open is printed, never what is in the mailbox.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::print_stderr
)]

mod live_support;

use std::collections::HashSet;

use live_support::{Live, PREFIX, Raw, client, live, session, unique};
use my_mail_auth::LiveTestSlot;
use my_mail_graph::{
    CalendarDate, ContactCard, ContactOutcome, ContactPlace, FolderId, GraphClient, Mailbox,
    PostalAddress, RuleAction, RuleOutcome, RuleTest, RuleWish, TransactionId, WishedAction,
};
use serde_json::json;

const MAIN: ContactPlace = ContactPlace::Main;

fn card(name: &str) -> ContactCard {
    ContactCard {
        given_name: "Test".to_owned(),
        surname: name.to_owned(),
        display_name: format!("Test {name}"),
        emails: vec![Mailbox {
            name: "Test".to_owned(),
            address: "test@example.com".to_owned(),
        }],
        business_phones: vec!["1".to_owned(), "2".to_owned()],
        birthday: CalendarDate::new(1984, 2, 29),
        home_address: PostalAddress {
            city: "Lisbon".to_owned(),
            ..PostalAddress::default()
        },
        groups: vec!["my-mail live test".to_owned()],
        notes: "Two\nlines".to_owned(),
        ..ContactCard::default()
    }
}

async fn one_contact(slot: LiveTestSlot, raw: &Raw, graph: &GraphClient<Live>) {
    let name = TransactionId::random().unwrap();
    assert_eq!(
        graph.settle_new_contact(&MAIN, &name).await.unwrap(),
        None,
        "{slot}"
    );
    let wanted = card(&unique());
    let made = graph.create_contact(&MAIN, &wanted, &name).await.unwrap();
    assert_eq!(made.card.differences(&wanted), [], "{slot}: kept as sent");
    assert_eq!(made.in_part, [], "{slot}");
    let found = graph.settle_new_contact(&MAIN, &name).await.unwrap();
    assert_eq!(
        found.map(|found| found.id),
        Some(made.id.clone()),
        "{slot}: found by its name"
    );

    let folder = graph
        .main_contact_folder()
        .await
        .unwrap()
        .expect("not empty");
    let folders = graph.contact_folders().await.unwrap();
    let is_listed = folders.iter().any(|listed| listed.id == folder);
    eprintln!("{slot}: the main folder is in the list of folders: {is_listed}");
    let round = graph.contact_round(&folder, None).await.unwrap();
    assert!(
        round
            .changes
            .iter()
            .any(|change| change.id() == Some(&made.id)),
        "{slot}"
    );

    let path = format!("/me/contacts/{}", made.id.as_str());
    raw.patch(&path, json!({"jobTitle": "Elsewhere"})).await;
    let mut changed = made.card.clone();
    changed.surname.push_str(" II");
    changed.birthday = None;
    changed.home_address = PostalAddress::default();
    let outcome = graph.change_contact(&MAIN, &made, &changed).await.unwrap();
    let ContactOutcome::Changed(now) = outcome else {
        panic!("{slot}: {outcome:?}")
    };
    changed.job_title.push_str("Elsewhere");
    changed.display_name.push_str(" II");
    assert_eq!(now.card.differences(&changed), [], "{slot}");
    let next = graph
        .contact_round(&folder, Some(&round.delta_link))
        .await
        .unwrap();
    assert!(
        next.changes
            .iter()
            .any(|change| change.id() == Some(&made.id)),
        "{slot}"
    );

    let phones = json!({"givenName": PREFIX, "homePhones": ["1", "2", "3"]});
    let phones = raw.post("/me/contacts", phones).await;
    let kept = phones["homePhones"].as_array().map(Vec::len);
    eprintln!("{slot}: of three phones at home are kept: {kept:?}");
    raw.delete(&format!("/me/contacts/{}", phones["id"].as_str().unwrap()))
        .await;

    graph.delete_contact(&MAIN, &made.id).await.unwrap();
    assert_eq!(
        graph.contact(&MAIN, &made.id).await.unwrap(),
        None,
        "{slot}"
    );
    graph.delete_contact(&MAIN, &made.id).await.unwrap();
}

async fn contacts(slot: LiveTestSlot) {
    let tokens = session(slot).await;
    let (raw, graph) = (Raw::new(tokens.clone()), client(&tokens, 50));
    let left = raw
        .get("/me/contacts?$top=100&$select=surname,givenName")
        .await;
    for contact in left["value"].as_array().unwrap() {
        let names = [&contact["surname"], &contact["givenName"]];
        if names
            .iter()
            .any(|name| name.as_str().is_some_and(|name| name.starts_with(PREFIX)))
        {
            raw.delete(&format!("/me/contacts/{}", contact["id"].as_str().unwrap()))
                .await;
        }
    }
    one_contact(slot, &raw, &graph).await;
}

async fn clean_rules(graph: &GraphClient<Live>) {
    for rule in graph.rules().await.unwrap() {
        if rule.name.starts_with(PREFIX) {
            graph.delete_rule(&rule).await.unwrap();
        }
    }
}

async fn rules(slot: LiveTestSlot) {
    let tokens = session(slot).await;
    let (raw, graph) = (Raw::new(tokens.clone()), client(&tokens, 50));
    clean_rules(&graph).await;
    let others = graph.rules().await.unwrap();
    let folder = raw
        .post("/me/mailFolders", json!({"displayName": unique()}))
        .await;
    let folder = folder["id"].as_str().unwrap().to_owned();
    let wish = |tests| RuleWish {
        name: unique(),
        tests,
        one_is_enough: false,
        exceptions: vec![RuleTest::WithFiles],
        actions: vec![WishedAction::Do(RuleAction::MoveTo(
            FolderId::from_stored(&folder).unwrap(),
        ))],
        stops: true,
    };
    // Words no mail has.
    let words = vec!["mymaillivetest a".to_owned(), "mymaillivetest b".to_owned()];
    let draft = wish(vec![RuleTest::SubjectHas(words)])
        .for_microsoft()
        .unwrap();
    let before: Vec<_> = others.iter().map(|rule| rule.id.clone()).collect();
    let last = others.last().map_or(0, |rule| rule.order);
    let first = graph.create_rule(&draft, last + 1).await.unwrap();
    assert!(draft.is_in(&first), "{slot}: {first:?}");
    let found = graph.settle_new_rule(&draft, &before).await.unwrap();
    assert_eq!(
        found.map(|found| found.id),
        Some(first.id.clone()),
        "{slot}"
    );
    let sender = vec!["mymaillivetest@example.com".to_owned()];
    let other = wish(vec![RuleTest::FromHas(sender)])
        .for_microsoft()
        .unwrap();
    let second = graph.create_rule(&other, last + 2).await.unwrap();

    let mut order = before.clone();
    order.extend([second.id.clone(), first.id.clone()]);
    let ordered = graph.order_rules(&order).await.unwrap();
    let ids: Vec<_> = ordered.iter().map(|rule| rule.id.clone()).collect();
    assert_eq!(ids, order, "{slot}: in the order asked for");

    // Are conditions that are left out taken away?
    let first = ordered.last().unwrap().clone();
    let outcome = graph.change_rule(&first, &other).await.unwrap();
    let is_whole = matches!(outcome, RuleOutcome::Changed(_));
    eprintln!("{slot}: a changed part of a rule is written whole: {is_whole}");
    assert!(is_whole, "{slot}: {outcome:?}");
    let off = graph.switch_rule(&second, false).await.unwrap();
    assert!(
        matches!(&off, RuleOutcome::Changed(rule) if !rule.is_on),
        "{slot}"
    );

    raw.delete_folder_for_good(&folder).await;
    for rule in graph.rules().await.unwrap() {
        if rule.id == first.id {
            let missed = graph
                .lost_rule_folders(std::slice::from_ref(&rule), &HashSet::new())
                .await
                .unwrap();
            eprintln!(
                "{slot}: a rule whose folder is gone is in error: {}; its folder is missed: {}",
                rule.has_error,
                missed.len()
            );
        }
    }
    clean_rules(&graph).await;
    let after = graph.rules().await.unwrap();
    assert_eq!(
        after.len(),
        others.len(),
        "{slot}: the other rules are still there"
    );
}

#[tokio::test]
#[ignore = "talks to Microsoft with the test accounts"]
async fn contacts_live() {
    if live() {
        contacts(LiveTestSlot::Work).await;
        contacts(LiveTestSlot::Personal).await;
    }
}

#[tokio::test]
#[ignore = "talks to Microsoft with the test accounts"]
async fn directory_live() {
    if live() {
        let graph = client(&session(LiveTestSlot::Work).await, 50);
        let found = graph.search_directory("a", 5).await.unwrap();
        eprintln!(
            "people found: {}, more: {}",
            found.people.len(),
            found.is_cut
        );
        let graph = client(&session(LiveTestSlot::Personal).await, 50);
        let error = graph.search_directory("a", 5).await.unwrap_err();
        eprintln!("a personal account is told: {:?}", error.kind());
    }
}

#[tokio::test]
#[ignore = "talks to Microsoft with the test accounts"]
async fn rules_live() {
    if live() {
        rules(LiveTestSlot::Work).await;
        rules(LiveTestSlot::Personal).await;
    }
}
