//! Searching the mailbox, against a fake Microsoft Graph.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use common::{base, client, fixture, json as answer, preferences};
use my_mail_graph::{ErrorKind, FolderId, GraphError, MAX_SEARCH_RESULTS};
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn message(id: &str) -> Value {
    json!({
        "id": id,
        "subject": "Budget",
        "receivedDateTime": "2026-12-01T10:00:00Z",
        "isRead": true,
        "parentFolderId": "FAKE-folder"
    })
}

fn page(ids: impl IntoIterator<Item = String>, next: Option<String>) -> ResponseTemplate {
    let items: Vec<Value> = ids.into_iter().map(|id| message(&id)).collect();
    let mut body = json!({ "value": items });
    if let Some(next) = next {
        body["@odata.nextLink"] = json!(next);
    }
    ResponseTemplate::new(200).set_body_json(body)
}

fn ids(names: &[&str]) -> Vec<String> {
    names.iter().map(|&name| name.to_owned()).collect()
}

#[tokio::test]
async fn every_page_is_read_and_nothing_comes_twice() {
    let server = MockServer::start().await;
    let search = "\"budget* AND from:\\\"nadia & co\\\"\"";
    Mock::given(method("GET"))
        .and(path("/v1.0/me/messages"))
        .and(query_param("$search", search))
        .and(query_param("$top", "100"))
        .and(query_param_is_missing("$orderby"))
        .and(query_param_is_missing("$filter"))
        .respond_with(page(
            ids(&["m1", "m2"]),
            Some(format!("{}/me/messages?$skiptoken=2", base(&server))),
        ))
        .expect(1)
        .mount(&server)
        .await;
    let mut second = json!({"value": [message("m2"), {"subject": "no id"}, message("m3"), 7]});
    second["@odata.nextLink"] = Value::Null;
    Mock::given(method("GET"))
        .and(query_param("$skiptoken", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(second))
        .expect(1)
        .mount(&server)
        .await;
    let found = client(&server).search_messages(search, None).await.unwrap();
    let names: Vec<&str> = found.messages.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(names, ["m1", "m2", "m3"]);
    assert!(!found.cut);
    assert_eq!(found.messages[0].subject, "Budget");
    for request in server.received_requests().await.unwrap() {
        assert_eq!(preferences(&request), ["IdType=\"ImmutableId\""]);
    }
}

#[tokio::test]
async fn a_folder_can_be_searched_alone() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1.0/me/mailFolders/FAKE-folder/messages"))
        .and(query_param("$search", "\"plan*\""))
        .respond_with(page(ids(&["m1"]), None))
        .expect(1)
        .mount(&server)
        .await;
    let folder = FolderId::from_stored("FAKE-folder").unwrap();
    let found = client(&server)
        .search_messages("\"plan*\"", Some(&folder))
        .await
        .unwrap();
    assert_eq!(found.messages.len(), 1);
}

#[tokio::test]
async fn a_search_ends_at_what_the_server_gives() {
    let server = MockServer::start().await;
    for from in [0, 600] {
        let mock = Mock::given(method("GET")).and(path("/v1.0/me/messages"));
        let mock = if from == 0 {
            mock.and(query_param_is_missing("$skip"))
        } else {
            mock.and(query_param("$skip", from.to_string()))
        };
        mock.respond_with(page(
            (from..from + 600).map(|n| format!("m{n}")),
            Some(format!(
                "{}/me/messages?$skip={}",
                base(&server),
                from + 600
            )),
        ))
        .expect(1)
        .mount(&server)
        .await;
    }
    let found = client(&server)
        .search_messages("\"a*\"", None)
        .await
        .unwrap();
    assert_eq!(found.messages.len(), MAX_SEARCH_RESULTS);
    assert!(found.cut);
}

#[tokio::test]
async fn pages_that_go_round_in_a_circle_end() {
    let server = MockServer::start().await;
    let next = format!("{}/me/messages?$skiptoken=1", base(&server));
    Mock::given(method("GET"))
        .respond_with(page(ids(&["m1"]), Some(next)))
        .expect(2)
        .mount(&server)
        .await;
    let error = client(&server)
        .search_messages("\"a*\"", None)
        .await
        .unwrap_err();
    assert!(matches!(error, GraphError::EndlessRound), "{error:?}");
}

#[tokio::test]
async fn a_link_to_somewhere_else_is_not_followed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(page(
            ids(&["m1"]),
            Some("https://graph.example/v1.0/me/messages".to_owned()),
        ))
        .expect(1)
        .mount(&server)
        .await;
    let error = client(&server)
        .search_messages("\"a*\"", None)
        .await
        .unwrap_err();
    assert!(matches!(error, GraphError::ForeignLink), "{error:?}");
}

#[tokio::test]
async fn failures_say_what_to_do_and_never_what_was_searched_for() {
    for (status, body, kind) in [
        (400, "error-bad-request.json", ErrorKind::Other),
        (403, "error-access-denied.json", ErrorKind::AccessDenied),
        (404, "error-item-not-found.json", ErrorKind::NotFound),
        (429, "error-throttled.json", ErrorKind::Throttled),
        (
            503,
            "error-service-unavailable.json",
            ErrorKind::ServiceUnavailable,
        ),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(answer(status, fixture(body, &server)))
            .mount(&server)
            .await;
        let error = client(&server)
            .search_messages("\"confidential*\"", None)
            .await
            .unwrap_err();
        assert_eq!(error.kind(), kind, "{error:?}");
        let text = format!("{error} {error:?}");
        assert!(!text.contains("confidential"), "{text}");
    }
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"no": "list"})))
        .mount(&server)
        .await;
    let error = client(&server)
        .search_messages("\"a*\"", None)
        .await
        .unwrap_err();
    assert!(
        matches!(error, GraphError::UnexpectedResponse { .. }),
        "{error:?}"
    );
}
