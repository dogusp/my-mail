//! Contacts and the organisation's directory against a fake Microsoft Graph: nothing is made twice, nothing written over
//! unseen, and nothing lost that was not read.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use common::{client, fixture, json, preferences};
use my_mail_graph::{
    ContactCard, ContactChange, ContactDelta, ContactField, ContactFolderId, ContactId,
    ContactOutcome, ContactPlace, ContactRecord, DeltaLink, ErrorKind, GraphClient, GraphError,
    Mailbox, PageNext, TransactionId,
};
use serde_json::{Value, json as value};
use wiremock::matchers::{header, method, path, query_param, query_param_contains};
use wiremock::{Mock, MockServer, ResponseTemplate};

const FOLDER: &str = "AAMkAGFAKEcontacts00AAA=";
const LENA: &str = "AAkALgAAFAKEcontact001AAA=";
const MAIN: ContactPlace = ContactPlace::Main;

fn folder() -> ContactFolderId {
    ContactFolderId::from_stored(FOLDER).unwrap()
}

fn delta_path() -> String {
    format!("/me/contactFolders/{FOLDER}/contacts/delta")
}

fn lena() -> String {
    format!("/me/contacts/{LENA}")
}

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
    let mut contact: Value = serde_json::from_str(&fixture("contacts-one.json", server)).unwrap();
    for (name, value) in changes.as_object().unwrap() {
        contact[name] = value.clone();
    }
    contact.to_string()
}

async fn known<T: my_mail_graph::AccessTokens>(client: &GraphClient<T>) -> ContactRecord {
    let id = ContactId::from_stored(LENA).unwrap();
    client.contact(&MAIN, &id).await.unwrap().unwrap()
}

fn name() -> TransactionId {
    TransactionId::from_stored("FAKE-contact-'1").unwrap()
}

fn mateo() -> ContactCard {
    ContactCard {
        given_name: "Mateo".to_owned(),
        emails: vec![Mailbox {
            name: "Mateo Ortiz".to_owned(),
            address: "mateo.ortiz@example.net".to_owned(),
        }],
        ..ContactCard::default()
    }
}

#[tokio::test]
async fn an_address_book_is_read_and_then_only_what_changed() {
    let server = MockServer::start().await;
    let page = |token: &'static str, body: &str| {
        Mock::given(method("GET"))
            .and(path(format!("/v1.0{}", delta_path())))
            .and(query_param(
                token.split_once('=').unwrap().0,
                token.split_once('=').unwrap().1,
            ))
            .respond_with(json(200, fixture(body, &server)))
    };
    page("$skiptoken=FAKE1", "contacts-delta-2.json")
        .mount(&server)
        .await;
    page("$deltatoken=FAKE1", "contacts-delta-changes.json")
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/v1.0{}", delta_path())))
        .and(query_param_contains("$select", "personalNotes"))
        .respond_with(json(200, fixture("contacts-delta-1.json", &server)))
        .mount(&server)
        .await;
    let client = client(&server);
    let first = client.contact_round(&folder(), None).await.unwrap();
    assert_eq!(first.changes.len(), 3);
    let ContactChange::Upsert(lena) = &first.changes[0] else {
        panic!("{:?}", first.changes)
    };
    assert_eq!(lena.folder, Some(folder()));
    assert_eq!(lena.in_part, []);
    assert_eq!(lena.card.emails.len(), 2);
    assert_eq!(lena.card.notes, "Prefers mornings.\nAway on Fridays.");
    assert_eq!(lena.card.groups, ["Platform team"]);
    assert_eq!(lena.card.birthday.unwrap().year_month_day(), (1984, 2, 2));
    assert_eq!(lena.card.business_address.city, "Berlin");

    // A change says "at least" what changed: the rest is asked for, and one gone meanwhile is left out.
    let lena_there = format!("/me/contactFolders/{FOLDER}/contacts/{LENA}");
    let body = fixture("contacts-one.json", &server);
    answers(&server, "GET", &lena_there, 200, body).await;
    let missing = fixture("error-item-not-found.json", &server);
    let oskar = format!("/me/contactFolders/{FOLDER}/contacts/AAkALgAAFAKEcontact002AAA=");
    answers(&server, "GET", &oskar, 404, missing).await;
    let second = client
        .contact_round(&folder(), Some(&first.delta_link))
        .await
        .unwrap();
    assert!(matches!(
        &second.changes[..],
        [ContactChange::Upsert(one), ContactChange::Removed { .. }] if one.id.as_str() == LENA
    ));
    for request in server.received_requests().await.unwrap() {
        assert!(
            preferences(&request)
                .iter()
                .any(|prefer| prefer.contains("ImmutableId"))
        );
    }
}

#[tokio::test]
async fn an_expired_link_and_a_round_without_end_are_told_apart() {
    let server = MockServer::start().await;
    let gone = value!({"error": {"code": "syncStateNotFound", "message": "x"}}).to_string();
    once(&server, "GET", &delta_path(), 410, gone).await;
    let client = client(&server);
    let link = format!("{}{}?$deltatoken=old", common::base(&server), delta_path());
    let link: DeltaLink<ContactChange> = DeltaLink::from_stored(&link).unwrap();
    let error = client
        .contact_round(&folder(), Some(&link))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::DeltaExpired);

    let same = fixture("contacts-delta-1.json", &server);
    answers(&server, "GET", &delta_path(), 200, same).await;
    let before = server.received_requests().await.unwrap().len();
    let folder = folder();
    let round = client.contact_round(&folder, None);
    let error = common::in_time(round).await.unwrap_err();
    assert!(matches!(error, GraphError::EndlessRound));
    assert_eq!(server.received_requests().await.unwrap().len(), before + 2);
    let page = client
        .contact_delta(ContactDelta::Start(&folder))
        .await
        .unwrap();
    assert!(matches!(page.next, PageNext::More(_)));
    let foreign = DeltaLink::from_stored("https://elsewhere.example.com/x").unwrap();
    let error = client
        .contact_delta(ContactDelta::Resume(&foreign))
        .await
        .unwrap_err();
    assert!(matches!(error, GraphError::InvalidLink));
}

#[tokio::test]
async fn folders_are_found_in_folders_and_the_main_one_by_its_contacts() {
    let server = MockServer::start().await;
    let empty = value!({"value": []}).to_string();
    answers(
        &server,
        "GET",
        "/me/contactFolders",
        200,
        fixture("contacts-folders.json", &server),
    )
    .await;
    let children =
        |id: &str| format!("/me/contactFolders/AAMkAGFAKEcontacts0{id}AAA=/childFolders");
    // The main one's children are in the list already.
    let friends = value!({"value": [{"id": "AAMkAGFAKEcontacts01AAA=", "displayName": "Friends"}]});
    answers(&server, "GET", &children("0"), 200, friends.to_string()).await;
    let rowing = fixture("contacts-child-folders.json", &server);
    answers(&server, "GET", &children("1"), 200, rowing).await;
    let missing = fixture("error-item-not-found.json", &server);
    answers(&server, "GET", &children("2"), 404, missing).await;
    let client = client(&server);
    let folders = client.contact_folders().await.unwrap();
    let names: Vec<_> = folders.iter().map(|folder| folder.name.as_str()).collect();
    assert_eq!(names, ["Contacts", "Friends", "Rowing"]);

    once(&server, "GET", "/me/contacts", 200, empty).await;
    assert_eq!(client.main_contact_folder().await.unwrap(), None);
    let one = value!({"value": [{"id": "c", "parentFolderId": FOLDER}]}).to_string();
    once(&server, "GET", "/me/contacts", 200, one).await;
    assert_eq!(client.main_contact_folder().await.unwrap(), Some(folder()));
    let odd = value!({"value": [{"id": "c"}]}).to_string();
    answers(&server, "GET", "/me/contacts", 200, odd).await;
    let error = client.main_contact_folder().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Other);
}

#[tokio::test]
async fn a_new_contact_is_sent_once_and_found_by_its_name() {
    let server = MockServer::start().await;
    once(&server, "POST", "/me/contacts", 503, String::new()).await;
    let client = client(&server);
    let error = client
        .create_contact(&MAIN, &mateo(), &name())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    let sent = sent(&server, "POST").await;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["givenName"], "Mateo");
    assert_eq!(
        sent[0]["emailAddresses"][0]["address"],
        "mateo.ortiz@example.net"
    );
    assert_eq!(
        sent[0]["singleValueExtendedProperties"][0]["value"],
        "FAKE-contact-'1"
    );
    // Nothing is said about what is not known.
    assert_eq!(sent[0].as_object().unwrap().len(), 3);

    let found = value!({"value": [value!({"id": "c9", "givenName": "Mateo"})]}).to_string();
    Mock::given(method("GET"))
        .and(path("/v1.0/me/contacts"))
        .and(query_param_contains(
            "$filter",
            "ep/value eq 'FAKE-contact-''1'",
        ))
        .respond_with(json(200, found))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    let found = client.settle_new_contact(&MAIN, &name()).await.unwrap();
    assert_eq!(found.unwrap().id.as_str(), "c9");
    answers(
        &server,
        "GET",
        "/me/contacts",
        200,
        value!({"value": []}).to_string(),
    )
    .await;
    assert_eq!(
        client.settle_new_contact(&MAIN, &name()).await.unwrap(),
        None
    );
}

#[tokio::test]
async fn a_contact_without_anybody_in_it_is_not_sent() {
    let server = MockServer::start().await;
    let client = client(&server);
    let nobody = ContactCard {
        notes: "x".to_owned(),
        ..ContactCard::default()
    };
    let mut many = mateo();
    many.emails = vec![many.emails[0].clone(); 4];
    for card in [nobody, many] {
        let error = client
            .create_contact(&MAIN, &card, &name())
            .await
            .unwrap_err();
        assert!(matches!(error, GraphError::InvalidInput(_)));
    }
    assert_eq!(server.received_requests().await.unwrap().len(), 0);
}

#[tokio::test]
async fn only_what_changed_is_sent_with_the_name_shown() {
    let server = MockServer::start().await;
    once(
        &server,
        "GET",
        &lena(),
        200,
        fixture("contacts-one.json", &server),
    )
    .await;
    // Meanwhile somebody changed the job and put her on the board, and her picture is another.
    let elsewhere = changed(
        &server,
        &value!({"changeKey": "FAKEother==", "jobTitle": "CTO", "categories": ["Platform team", "Board"]}),
    );
    answers(&server, "GET", &lena(), 200, elsewhere.clone()).await;
    answers(&server, "PATCH", &lena(), 200, elsewhere).await;
    let client = client(&server);
    let known = known(&client).await;
    let mut wanted = known.card.clone();
    wanted.mobile_phone = String::new();
    wanted.groups = vec!["Family".to_owned()];
    let outcome = client.change_contact(&MAIN, &known, &wanted).await.unwrap();
    assert!(matches!(outcome, ContactOutcome::Changed(now) if now.card.job_title == "CTO"));
    let sent = sent(&server, "PATCH").await;
    assert_eq!(
        sent,
        [
            value!({"mobilePhone": null, "categories": ["Board", "Family"], "displayName": "Lena Fischer"})
        ]
    );
    // Nothing to change: nothing is asked.
    let before = server.received_requests().await.unwrap().len();
    client
        .change_contact(&MAIN, &known, &known.card)
        .await
        .unwrap();
    assert_eq!(server.received_requests().await.unwrap().len(), before);
}

#[tokio::test]
async fn the_same_field_changed_elsewhere_is_not_written_over() {
    let server = MockServer::start().await;
    once(
        &server,
        "GET",
        &lena(),
        200,
        fixture("contacts-one.json", &server),
    )
    .await;
    let elsewhere = changed(&server, &value!({"mobilePhone": "+49 30 5550 0199"}));
    answers(&server, "GET", &lena(), 200, elsewhere).await;
    let client = client(&server);
    let known = known(&client).await;
    let mut wanted = known.card.clone();
    wanted.mobile_phone = "+49 30 5550 0177".to_owned();
    let outcome = client.change_contact(&MAIN, &known, &wanted).await.unwrap();
    let ContactOutcome::ChangedElsewhere { now, fields } = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(fields, [ContactField::MobilePhone]);
    assert_eq!(sent(&server, "PATCH").await.len(), 0);
    // "Keep mine": on top of what is there now.
    answers(
        &server,
        "PATCH",
        &lena(),
        200,
        fixture("contacts-one.json", &server),
    )
    .await;
    let outcome = client.change_contact(&MAIN, &now, &wanted).await.unwrap();
    assert!(matches!(outcome, ContactOutcome::Changed(_)));
}

#[tokio::test]
async fn a_field_that_was_not_read_whole_is_not_written() {
    let server = MockServer::start().await;
    let long = changed(&server, &value!({"nickName": "x".repeat(2_000)}));
    answers(&server, "GET", &lena(), 200, long).await;
    let client = client(&server);
    let known = known(&client).await;
    assert_eq!(known.in_part, [ContactField::NickName]);
    let mut wanted = known.card.clone();
    wanted.nick_name = "Leni".to_owned();
    let error = client
        .change_contact(&MAIN, &known, &wanted)
        .await
        .unwrap_err();
    assert!(matches!(error, GraphError::InvalidInput(_)));
    assert_eq!(sent(&server, "PATCH").await.len(), 0);
}

#[tokio::test]
async fn a_change_ends_in_what_is_known_about_it() {
    let missing = |server: &MockServer| fixture("error-item-not-found.json", server);
    for (status, kind) in [
        (503, Some(ErrorKind::OutcomeUnknown)),
        (429, Some(ErrorKind::Throttled)),
        (403, Some(ErrorKind::AccessDenied)),
        (404, None),
    ] {
        let server = MockServer::start().await;
        answers(
            &server,
            "GET",
            &lena(),
            200,
            fixture("contacts-one.json", &server),
        )
        .await;
        let body = if status == 404 {
            missing(&server)
        } else {
            String::new()
        };
        answers(&server, "PATCH", &lena(), status, body).await;
        let client = client(&server);
        let known = known(&client).await;
        let mut wanted = known.card.clone();
        wanted.given_name = "Leni".to_owned();
        let outcome = client.change_contact(&MAIN, &known, &wanted).await;
        match kind {
            Some(kind) => assert_eq!(outcome.unwrap_err().kind(), kind),
            None => assert_eq!(outcome.unwrap(), ContactOutcome::Gone),
        }
        // The name shown was made of its parts, and follows them.
        let sent = sent(&server, "PATCH").await;
        assert_eq!(
            sent,
            [value!({"givenName": "Leni", "displayName": "Leni Fischer"})]
        );
    }
    let server = MockServer::start().await;
    once(
        &server,
        "GET",
        &lena(),
        200,
        fixture("contacts-one.json", &server),
    )
    .await;
    answers(&server, "GET", &lena(), 404, missing(&server)).await;
    answers(&server, "DELETE", &lena(), 404, missing(&server)).await;
    let client = client(&server);
    let known = known(&client).await;
    let outcome = client
        .change_contact(&MAIN, &known, &mateo())
        .await
        .unwrap();
    assert_eq!(outcome, ContactOutcome::Gone);
    client.delete_contact(&MAIN, &known.id).await.unwrap();
}

#[tokio::test]
async fn a_token_refused_in_between_means_looking_again() {
    let server = MockServer::start().await;
    answers(
        &server,
        "GET",
        &lena(),
        200,
        fixture("contacts-one.json", &server),
    )
    .await;
    once(&server, "PATCH", &lena(), 401, String::new()).await;
    answers(
        &server,
        "PATCH",
        &lena(),
        200,
        fixture("contacts-one.json", &server),
    )
    .await;
    let client = client(&server);
    let known = known(&client).await;
    let mut wanted = known.card.clone();
    wanted.job_title = "CTO".to_owned();
    let outcome = client.change_contact(&MAIN, &known, &wanted).await.unwrap();
    assert!(matches!(outcome, ContactOutcome::Changed(_)));
    let requests = server.received_requests().await.unwrap();
    let verbs: Vec<_> = requests
        .iter()
        .map(|request| request.method.as_str())
        .collect();
    assert_eq!(verbs, ["GET", "GET", "PATCH", "GET", "PATCH"]);
}

#[tokio::test]
async fn the_directory_is_searched_as_microsoft_wants_it() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1.0/users"))
        .and(header("ConsistencyLevel", "eventual"))
        .and(query_param(
            "$search",
            "\"displayName:len\\\"\" OR \"mail:len\\\"\"",
        ))
        .and(query_param("$top", "2"))
        .respond_with(json(200, fixture("directory.json", &server)))
        .mount(&server)
        .await;
    let client = client(&server);
    let found = client.search_directory(" len\" ", 2).await.unwrap();
    // Of the two that were asked for, one has no address.
    assert_eq!(found.people.len(), 1);
    assert!(found.is_cut);
    let error = client.search_directory("  ", 2).await.unwrap_err();
    assert!(matches!(error, GraphError::InvalidInput(_)));
}

#[tokio::test]
async fn without_the_permission_the_directory_is_closed() {
    let server = MockServer::start().await;
    let denied = value!({"error": {"code": "Authorization_RequestDenied", "message": "x"}});
    Mock::given(path("/v1.0/users"))
        .respond_with(ResponseTemplate::new(403).set_body_json(denied))
        .mount(&server)
        .await;
    let error = client(&server)
        .search_directory("lena", 10)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AccessDenied);
}

fn page(server: &MockServer, items: &[Value], next: Option<&str>) -> String {
    let mut page = value!({ "value": items });
    if let Some(next) = next {
        page["@odata.nextLink"] = format!("{}/{next}", common::base(server)).into();
    }
    page.to_string()
}

#[tokio::test]
async fn an_empty_page_is_no_answer_while_there_is_another() {
    let server = MockServer::start().await;
    let one = value!({"id": "c1", "surname": "Fischer", "parentFolderId": FOLDER});
    for (skip, body) in [
        ("1", page(&server, &[], Some("me/contacts?$skip=2"))),
        ("2", page(&server, &[one], None)),
    ] {
        Mock::given(method("GET"))
            .and(path("/v1.0/me/contacts"))
            .and(query_param("$skip", skip))
            .respond_with(json(200, body))
            .with_priority(1)
            .mount(&server)
            .await;
    }
    let first = page(&server, &[], Some("me/contacts?$skip=1"));
    answers(&server, "GET", "/me/contacts", 200, first).await;
    let client = client(&server);
    let found = client.settle_new_contact(&MAIN, &name()).await.unwrap();
    assert_eq!(found.unwrap().id.as_str(), "c1");
    assert_eq!(client.main_contact_folder().await.unwrap(), Some(folder()));
    for request in server.received_requests().await.unwrap() {
        let prefers = preferences(&request);
        assert!(prefers.iter().any(|prefer| prefer.contains("ImmutableId")));
    }
}

#[tokio::test]
async fn looking_for_a_contact_in_circles_ends_and_is_no_answer() {
    let server = MockServer::start().await;
    let same = page(&server, &[], Some("me/contacts?$skip=1"));
    answers(&server, "GET", "/me/contacts", 200, same).await;
    let client = client(&server);
    let name = name();
    let found = client.settle_new_contact(&MAIN, &name);
    let error = common::in_time(found).await.unwrap_err();
    assert!(matches!(error, GraphError::EndlessRound));
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
    let server = MockServer::start().await;
    let foreign = value!({"value": [], "@odata.nextLink": "https://elsewhere.example.com/x"});
    answers(&server, "GET", "/me/contacts", 200, foreign.to_string()).await;
    let error = common::client(&server)
        .settle_new_contact(&MAIN, &name)
        .await
        .unwrap_err();
    assert!(matches!(error, GraphError::ForeignLink));
}

#[tokio::test]
async fn the_directory_is_read_on_until_there_are_enough() {
    let server = MockServer::start().await;
    let person = |n: u8| {
        value!({"id": format!("p{n}"), "displayName": format!("Person {n}"),
            "mail": format!("person{n}@example.com")})
    };
    Mock::given(method("GET"))
        .and(path("/v1.0/users"))
        .and(query_param("$skiptoken", "2"))
        .and(header("ConsistencyLevel", "eventual"))
        .respond_with(json(200, page(&server, &[person(2), person(3)], None)))
        .with_priority(1)
        .mount(&server)
        .await;
    let first = page(&server, &[person(1)], Some("users?$skiptoken=2"));
    answers(&server, "GET", "/users", 200, first).await;
    let client = client(&server);
    for (most, count, is_cut) in [(1, 1, true), (2, 2, true), (3, 3, false), (9, 3, false)] {
        let found = client.search_directory("person", most).await.unwrap();
        assert_eq!(
            (found.people.len(), found.is_cut),
            (count, is_cut),
            "{most}"
        );
    }
}

#[tokio::test]
async fn a_contact_that_makes_no_sense_does_not_stop_the_others() {
    let server = MockServer::start().await;
    let link = format!("{}{}?$deltatoken=x", common::base(&server), delta_path());
    let round = value!({"@odata.deltaLink": link, "value": [
        serde_json::from_str::<Value>(&fixture("contacts-one.json", &server)).unwrap(),
        {"surname": "Nameless"},
        {"surname": "Nameless"},
    ]});
    answers(&server, "GET", &delta_path(), 200, round.to_string()).await;
    let round = client(&server)
        .contact_round(&folder(), None)
        .await
        .unwrap();
    let unread = ContactChange::Unreadable { id: None };
    assert_eq!(round.changes.len(), 3);
    assert_eq!(
        round.changes.iter().filter(|one| **one == unread).count(),
        2
    );
}

#[tokio::test]
async fn a_field_that_grew_too_long_elsewhere_is_not_written() {
    let as_long_as_read = "x".repeat(1_024);
    let longer = "x".repeat(1_500);
    // The nickname itself, and the name shown, which is sent along with every change.
    for field in ["nickName", "displayName"] {
        let server = MockServer::start().await;
        let before = changed(&server, &value!({ field: as_long_as_read }));
        once(&server, "GET", &lena(), 200, before).await;
        let now = changed(&server, &value!({ field: longer }));
        answers(&server, "GET", &lena(), 200, now).await;
        let client = client(&server);
        let known = known(&client).await;
        assert_eq!(known.in_part, []);
        let mut wanted = known.card.clone();
        wanted.nick_name = "Leni".to_owned();
        let outcome = client.change_contact(&MAIN, &known, &wanted).await;
        assert!(
            matches!(outcome, Err(GraphError::InvalidInput(_))),
            "{field}"
        );
        assert_eq!(sent(&server, "PATCH").await.len(), 0);
    }
}

#[tokio::test]
async fn a_contact_too_large_for_any_answer_is_named() {
    let server = MockServer::start().await;
    let huge = changed(
        &server,
        &value!({"personalNotes": "x".repeat(33 * 1024 * 1024)}),
    );
    let link = format!("{}{}?$deltatoken=x", common::base(&server), delta_path());
    let page = format!(r#"{{"value":[{huge}],"@odata.deltaLink":"{link}"}}"#);
    answers(&server, "GET", &delta_path(), 200, page).await;
    let one = format!("/me/contactFolders/{FOLDER}/contacts/{LENA}");
    answers(&server, "GET", &one, 200, huge).await;
    let round = client(&server)
        .contact_round(&folder(), None)
        .await
        .unwrap();
    let id = ContactId::from_stored(LENA);
    assert_eq!(round.changes, [ContactChange::Unreadable { id }]);
}
