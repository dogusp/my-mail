//! Rules at Microsoft against a fake Graph.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::collections::HashSet;

use common::{client, fixture, json};
use my_mail_graph::{
    ErrorKind, FolderId, GraphError, RuleAction, RuleDraft, RuleId, RuleLock, RuleOutcome,
    RuleRecord, RuleTest, RuleWish, WishedAction,
};
use serde_json::{Value, json as value};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer};

const RULES: &str = "/me/mailFolders/inbox/messageRules";
const TRAVEL: &str = "/me/mailFolders/inbox/messageRules/AQAAFAKErule1=";

async fn answers(server: &MockServer, verb: &str, at: &str, status: u16, body: String) {
    Mock::given(method(verb))
        .and(path(format!("/v1.0{at}")))
        .respond_with(json(status, body))
        .mount(server)
        .await;
}

async fn once(server: &MockServer, verb: &str, at: &str, status: u16, body: String) {
    Mock::given(method(verb))
        .and(path(format!("/v1.0{at}")))
        .respond_with(json(status, body))
        .up_to_n_times(1)
        .mount(server)
        .await;
}

async fn sent(server: &MockServer, verb: &str) -> Vec<Value> {
    let requests = server.received_requests().await.unwrap();
    let requests = requests
        .iter()
        .filter(|request| request.method.as_str() == verb);
    requests
        .map(|request| request.body_json().unwrap_or(Value::Null))
        .collect()
}

fn changed(server: &MockServer, changes: &Value) -> String {
    let mut rule: Value = serde_json::from_str(&fixture("rules-one.json", server)).unwrap();
    for (name, value) in changes.as_object().unwrap() {
        rule[name] = value.clone();
    }
    rule.to_string()
}

async fn listed(server: &MockServer) -> Vec<RuleRecord> {
    once(server, "GET", RULES, 200, fixture("rules.json", server)).await;
    client(server).rules().await.unwrap()
}

/// "Travel", and marked as read as well.
fn wanted(rule: &RuleRecord) -> RuleDraft {
    let mut wish = RuleWish::of(rule).unwrap();
    wish.actions.push(WishedAction::Do(RuleAction::MarkRead));
    wish.for_microsoft().unwrap()
}

fn read_too(server: &MockServer) -> String {
    let actions = value!({"moveToFolder": "AAMkAGFAKEtravel00AAA=", "markAsRead": true,
        "stopProcessingRules": true});
    changed(server, &value!({ "actions": actions }))
}

#[tokio::test]
async fn rules_come_in_the_order_they_run_and_say_what_is_locked() {
    let server = MockServer::start().await;
    let rules = listed(&server).await;
    let names: Vec<_> = rules.iter().map(|rule| rule.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Travel",
            "Build reports",
            "Priya’s files",
            "Copy to the assistant",
            "Old newsletter"
        ]
    );
    let locks: Vec<_> = rules.iter().map(RuleRecord::lock).collect();
    assert_eq!(locks, [None, None, None, Some(RuleLock::Forwards), None]);
    assert!(RuleWish::of(&rules[3]).is_none());
    assert!(rules[4].has_error);

    // One folder is known, one is asked for, one is gone.
    let folder = |name: &str| FolderId::from_stored(&format!("AAMkAGFAKE{name}00AAA=")).unwrap();
    let there = value!({"id": "AAMkAGFAKEreports00AAA=", "displayName": "Reports"}).to_string();
    answers(
        &server,
        "GET",
        "/me/mailFolders/AAMkAGFAKEreports00AAA=",
        200,
        there,
    )
    .await;
    let missing = fixture("error-item-not-found.json", &server);
    answers(
        &server,
        "GET",
        "/me/mailFolders/AAMkAGFAKEgone00AAA=",
        404,
        missing,
    )
    .await;
    let known = HashSet::from([folder("travel")]);
    let lost = client(&server)
        .lost_rule_folders(&rules, &known)
        .await
        .unwrap();
    assert_eq!(lost, HashSet::from([folder("gone")]));
}

#[tokio::test]
async fn a_new_rule_is_sent_once_and_found_by_what_it_says() {
    let server = MockServer::start().await;
    once(&server, "POST", RULES, 502, String::new()).await;
    let wish = RuleWish {
        name: "Build reports".to_owned(),
        tests: vec![RuleTest::SubjectHas(vec!["nightly build".to_owned()])],
        one_is_enough: true,
        exceptions: vec![],
        actions: vec![
            WishedAction::Do(RuleAction::MarkRead),
            WishedAction::Do(RuleAction::MoveTo(
                FolderId::from_stored("FAKEother").unwrap(),
            )),
        ],
        stops: false,
    };
    let draft = wish.for_microsoft().unwrap();
    let client = client(&server);
    let error = client.create_rule(&draft, 6).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    let body = value!({
        "displayName": "Build reports", "sequence": 6, "isEnabled": true, "exceptions": {},
        "conditions": {"subjectContains": ["nightly build"]},
        "actions": {"markAsRead": true, "moveToFolder": "FAKEother"}
    });
    assert_eq!(sent(&server, "POST").await, [body]);
    answers(&server, "GET", RULES, 200, fixture("rules.json", &server)).await;
    // Its folder is named by another of its ids there.
    let folder = value!({"id": "FAKEother", "displayName": "Reports", "parentFolderId": "FAKEtop",
        "childFolderCount": 0, "totalItemCount": 0, "unreadItemCount": 0});
    answers(
        &server,
        "GET",
        "/me/mailFolders/AAMkAGFAKEreports00AAA=",
        200,
        folder.to_string(),
    )
    .await;
    let found = client.settle_new_rule(&draft, &[]).await.unwrap().unwrap();
    assert_eq!(found.order, 2);
    assert_eq!(
        client.settle_new_rule(&draft, &[found.id]).await.unwrap(),
        None
    );

    let mut nameless = wish;
    nameless.name = String::new();
    let nameless = nameless.for_microsoft().unwrap();
    let error = client.create_rule(&nameless, 6).await.unwrap_err();
    assert!(matches!(error, GraphError::InvalidInput(_)));
}

#[tokio::test]
async fn a_rule_is_compared_before_it_is_changed() {
    let server = MockServer::start().await;
    let travel = listed(&server).await.remove(0);
    let client = client(&server);
    let draft = wanted(&travel);
    // Switched off or moved elsewhere is no reason to stop.
    let off = changed(&server, &value!({"isEnabled": false, "sequence": 4}));
    once(&server, "GET", TRAVEL, 200, off).await;
    once(&server, "PATCH", TRAVEL, 200, read_too(&server)).await;
    let outcome = client.change_rule(&travel, &draft).await.unwrap();
    assert!(matches!(outcome, RuleOutcome::Changed(_)));
    let body = sent(&server, "PATCH").await.remove(0);
    assert_eq!(body["actions"]["markAsRead"], true);
    assert!(body.get("isEnabled").is_none() && body.get("sequence").is_none());

    // Taken, and yet another rule.
    once(
        &server,
        "GET",
        TRAVEL,
        200,
        fixture("rules-one.json", &server),
    )
    .await;
    once(
        &server,
        "PATCH",
        TRAVEL,
        200,
        fixture("rules-one.json", &server),
    )
    .await;
    let outcome = client.change_rule(&travel, &draft).await.unwrap();
    assert!(matches!(outcome, RuleOutcome::TakenDifferently(_)));

    let other = changed(&server, &value!({"conditions": {"subjectContains": ["X"]}}));
    once(&server, "GET", TRAVEL, 200, other).await;
    let outcome = client.change_rule(&travel, &draft).await.unwrap();
    assert!(matches!(outcome, RuleOutcome::ChangedElsewhere(_)));
    let missing = fixture("error-item-not-found.json", &server);
    answers(&server, "GET", TRAVEL, 404, missing).await;
    let outcome = client.change_rule(&travel, &draft).await.unwrap();
    assert_eq!(outcome, RuleOutcome::Gone);
    assert_eq!(sent(&server, "PATCH").await.len(), 2);
}

#[tokio::test]
async fn a_change_whose_answer_is_lost_may_be_asked_for_again() {
    for (status, kind) in [
        (500, ErrorKind::OutcomeUnknown),
        (429, ErrorKind::Throttled),
        (403, ErrorKind::AccessDenied),
    ] {
        let server = MockServer::start().await;
        let travel = listed(&server).await.remove(0);
        once(
            &server,
            "GET",
            TRAVEL,
            200,
            fixture("rules-one.json", &server),
        )
        .await;
        once(&server, "PATCH", TRAVEL, status, String::new()).await;
        let client = client(&server);
        let draft = wanted(&travel);
        let error = client.change_rule(&travel, &draft).await.unwrap_err();
        assert_eq!(error.kind(), kind);
        // It was done after all: that is no change by somebody else.
        answers(&server, "GET", TRAVEL, 200, read_too(&server)).await;
        answers(&server, "PATCH", TRAVEL, 200, read_too(&server)).await;
        if status == 500 {
            let outcome = client.change_rule(&travel, &draft).await.unwrap();
            assert!(matches!(outcome, RuleOutcome::Changed(_)));
        }
    }
}

#[tokio::test]
async fn a_rule_that_forwards_can_be_stopped_and_not_edited() {
    let server = MockServer::start().await;
    let rules = listed(&server).await;
    let forwards = &rules[3];
    let client = client(&server);
    let error = client
        .change_rule(forwards, &wanted(&rules[0]))
        .await
        .unwrap_err();
    assert!(matches!(error, GraphError::InvalidInput(_)));
    let at = format!("{RULES}/{}", forwards.id.as_str());
    // It says something else by now; stopping it is right all the same.
    let now = changed(&server, &value!({"displayName": "Another"}));
    once(&server, "GET", &at, 200, now).await;
    let off = changed(&server, &value!({"isEnabled": false}));
    answers(&server, "PATCH", &at, 200, off).await;
    let outcome = client.switch_rule(forwards, false).await.unwrap();
    assert!(matches!(outcome, RuleOutcome::Changed(rule) if !rule.is_on));
    assert_eq!(sent(&server, "PATCH").await, [value!({"isEnabled": false})]);
    let read_only = changed(&server, &value!({"isReadOnly": true}));
    once(&server, "GET", &at, 200, read_only).await;
    assert!(client.switch_rule(forwards, true).await.is_err());
    let missing = fixture("error-item-not-found.json", &server);
    answers(&server, "GET", &at, 404, missing.clone()).await;
    let outcome = client.switch_rule(forwards, false).await.unwrap();
    assert_eq!(outcome, RuleOutcome::Gone);
    assert_eq!(sent(&server, "PATCH").await.len(), 1);
}

#[tokio::test]
async fn a_rule_is_deleted_only_as_it_was_seen() {
    let server = MockServer::start().await;
    let travel = listed(&server).await.remove(0);
    let client = client(&server);
    let missing = fixture("error-item-not-found.json", &server);
    answers(&server, "DELETE", TRAVEL, 204, String::new()).await;
    for other in [
        value!({"conditions": {"senderContains": ["boss"]}}),
        value!({"isEnabled": !travel.is_on}),
    ] {
        once(&server, "GET", TRAVEL, 200, changed(&server, &other)).await;
        let outcome = client.delete_rule(&travel).await.unwrap();
        assert!(
            matches!(outcome, RuleOutcome::ChangedElsewhere(_)),
            "{outcome:?}"
        );
    }
    let read_only = changed(&server, &value!({"isReadOnly": true}));
    once(&server, "GET", TRAVEL, 200, read_only).await;
    assert!(client.delete_rule(&travel).await.is_err());
    once(&server, "GET", TRAVEL, 404, missing).await;
    assert_eq!(
        client.delete_rule(&travel).await.unwrap(),
        RuleOutcome::Gone
    );
    assert_eq!(sent(&server, "DELETE").await, [] as [Value; 0]);
    let same = changed(&server, &value!({}));
    once(&server, "GET", TRAVEL, 200, same).await;
    assert_eq!(
        client.delete_rule(&travel).await.unwrap(),
        RuleOutcome::Gone
    );
    assert_eq!(sent(&server, "DELETE").await.len(), 1);
}

#[tokio::test]
async fn a_rule_is_switched_on_only_as_it_was_seen() {
    let server = MockServer::start().await;
    let travel = listed(&server).await.remove(0);
    let client = client(&server);
    let forwards = changed(
        &server,
        &value!({"isEnabled": false, "actions": {"forwardTo": [{"emailAddress": {"address": "x@example.net"}}]}}),
    );
    once(&server, "GET", TRAVEL, 200, forwards).await;
    let outcome = client.switch_rule(&travel, true).await.unwrap();
    assert!(matches!(outcome, RuleOutcome::ChangedElsewhere(now) if !now.forwards.is_empty()));
    assert_eq!(sent(&server, "PATCH").await.len(), 0);
    let same = fixture("rules-one.json", &server);
    answers(&server, "GET", TRAVEL, 200, same.clone()).await;
    for (status, kind) in [
        (500, ErrorKind::OutcomeUnknown),
        (429, ErrorKind::Throttled),
        (403, ErrorKind::AccessDenied),
    ] {
        once(&server, "PATCH", TRAVEL, status, String::new()).await;
        let error = client.switch_rule(&travel, true).await.unwrap_err();
        assert_eq!(error.kind(), kind);
    }
    let missing = fixture("error-item-not-found.json", &server);
    once(&server, "PATCH", TRAVEL, 404, missing).await;
    let gone = client.switch_rule(&travel, true).await.unwrap();
    assert_eq!(gone, RuleOutcome::Gone);
    answers(&server, "PATCH", TRAVEL, 200, same).await;
    let on = client.switch_rule(&travel, true).await.unwrap();
    assert!(matches!(on, RuleOutcome::Changed(_)));
}

#[tokio::test]
async fn the_folder_of_a_rule_is_part_of_what_it_says() {
    let into = |server: &MockServer, folder: &str| {
        let actions = value!({"moveToFolder": folder, "stopProcessingRules": true});
        changed(server, &value!({ "actions": actions }))
    };
    // What the server has now, the folder's own id when it is asked for, and whether that is what was wanted.
    for (now, own_id, is_wanted) in [
        ("folder-b", Some("folder-b"), false),
        ("folder-b", None, false),
        ("folder-c", None, true),
        // Another name for the same folder.
        ("other-c", Some("folder-c"), true),
    ] {
        let server = MockServer::start().await;
        let travel = listed(&server).await.remove(0);
        answers(&server, "GET", TRAVEL, 200, into(&server, now)).await;
        let at = format!("/me/mailFolders/{now}");
        if let Some(id) = own_id {
            let folder = value!({"id": id, "displayName": "Trips", "parentFolderId": "top",
                "childFolderCount": 0, "totalItemCount": 0, "unreadItemCount": 0});
            answers(&server, "GET", &at, 200, folder.to_string()).await;
        } else {
            let missing = fixture("error-item-not-found.json", &server);
            answers(&server, "GET", &at, 404, missing).await;
        }
        let mut wish = RuleWish::of(&travel).unwrap();
        for action in &mut wish.actions {
            if let WishedAction::Do(RuleAction::MoveTo(folder)) = action {
                *folder = FolderId::from_stored("folder-c").unwrap();
            }
        }
        let wanted = wish.for_microsoft().unwrap();
        let client = client(&server);
        let outcome = client.change_rule(&travel, &wanted).await.unwrap();
        assert_eq!(
            matches!(outcome, RuleOutcome::Changed(_)),
            is_wanted,
            "{now}"
        );
        assert_eq!(
            matches!(outcome, RuleOutcome::ChangedElsewhere(_)),
            !is_wanted
        );
        assert_eq!(sent(&server, "PATCH").await.len(), 0);
        let list = format!("{{\"value\": [{}]}}", into(&server, now));
        answers(&server, "GET", RULES, 200, list).await;
        let found = client.settle_new_rule(&wanted, &[]).await.unwrap();
        assert_eq!(found.is_some(), is_wanted, "{now}");
    }
}

#[tokio::test]
async fn a_rule_that_says_too_little_does_not_hide_the_others() {
    let server = MockServer::start().await;
    let mut list: Value = serde_json::from_str(&fixture("rules.json", &server)).unwrap();
    let all = list["value"].as_array().unwrap().len();
    list["value"][0].as_object_mut().unwrap().remove("sequence");
    list["value"][0]
        .as_object_mut()
        .unwrap()
        .remove("isEnabled");
    answers(&server, "GET", RULES, 200, list.to_string()).await;
    let rules = client(&server).rules().await.unwrap();
    assert_eq!(rules.len(), all);
    let odd = rules.last().unwrap();
    assert!(odd.is_on && matches!(odd.lock(), Some(RuleLock::Unknown(_))));
}

#[tokio::test]
async fn an_order_that_never_comes_right_is_shown_as_it_is() {
    let server = MockServer::start().await;
    let ids: Vec<RuleId> = listed(&server)
        .await
        .into_iter()
        .map(|rule| rule.id)
        .collect();
    // A server that says yes and moves nothing.
    answers(&server, "GET", RULES, 200, fixture("rules.json", &server)).await;
    let missing = fixture("error-item-not-found.json", &server);
    answers(&server, "PATCH", TRAVEL, 404, missing).await;
    let second = format!("{RULES}/{}", ids[1].as_str());
    answers(
        &server,
        "PATCH",
        &second,
        200,
        fixture("rules-one.json", &server),
    )
    .await;
    let client = client(&server);
    let mut order = ids.clone();
    order.swap(0, 1);
    let rules = client.order_rules(&order).await.unwrap();
    assert_eq!(rules[0].id, ids[0]);
    assert_eq!(sent(&server, "PATCH").await.len(), 6);
}

#[tokio::test]
async fn a_refusal_ends_the_ordering() {
    let server = MockServer::start().await;
    let mut ids: Vec<RuleId> = listed(&server)
        .await
        .into_iter()
        .map(|rule| rule.id)
        .collect();
    answers(&server, "GET", RULES, 200, fixture("rules.json", &server)).await;
    ids.swap(0, 1);
    let at = format!("{RULES}/{}", ids[0].as_str());
    answers(&server, "PATCH", &at, 403, String::new()).await;
    let error = client(&server).order_rules(&ids).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AccessDenied);
}
