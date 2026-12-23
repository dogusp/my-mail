//! Folders, categories, Focused and Other for a sender, and automatic replies, against a fake
//! Microsoft Graph.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::{client, fixture, json};
use my_mail_graph::{
    AutomaticRepliesChange, CategoryColor, CategoryId, Destination, ErrorKind, FolderId,
    FolderRecord, GraphError, Inference, Mailbox, OutsideAudience, ReplyPeriod, SenderInferenceId,
    WellKnownFolder,
};
use serde_json::{Value, json as value};
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const FOLDER_ID: &str = "AAMkAGFAKE-folder=";
const FOLDER: &str = "/v1.0/me/mailFolders/AAMkAGFAKE-folder=";

fn folder() -> FolderId {
    FolderId::from_stored("AAMkAGFAKE-folder=").unwrap()
}

fn folder_answer(status: u16, name: &str, server: &MockServer) -> ResponseTemplate {
    json(
        status,
        fixture("folder-created.json", server).replace("{{name}}", name),
    )
}

fn exists(server: &MockServer) -> ResponseTemplate {
    json(409, fixture("error-folder-exists.json", server))
}

#[tokio::test]
async fn folders_are_created_renamed_and_moved() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1.0/me/mailFolders"))
        .and(body_json(value!({"displayName": "Projects"})))
        .respond_with(folder_answer(201, "Projects", &server))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{FOLDER}/childFolders")))
        .and(body_json(value!({"displayName": "2026"})))
        .respond_with(folder_answer(201, "2026", &server))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(FOLDER))
        .and(body_json(value!({"displayName": "2027"})))
        .respond_with(folder_answer(200, "2027", &server))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{FOLDER}/move")))
        .and(body_json(value!({"destinationId": "msgfolderroot"})))
        .respond_with(folder_answer(200, "2027", &server))
        .expect(1)
        .mount(&server)
        .await;
    let graph = client(&server);
    let made = graph.create_folder(None, " Projects ").await.unwrap();
    assert_eq!(
        (made.id, made.display_name.as_str()),
        (folder(), "Projects")
    );
    graph.create_folder(Some(&folder()), "2026").await.unwrap();
    graph.rename_folder(&folder(), "2027").await.unwrap();
    graph
        .move_folder(&folder(), &Destination::WellKnown(WellKnownFolder::Root))
        .await
        .unwrap();
    assert!(matches!(
        graph.create_folder(None, " ").await,
        Err(GraphError::InvalidInput(_))
    ));
    assert!(matches!(
        graph.rename_folder(&folder(), "a\nb").await,
        Err(GraphError::InvalidInput(_))
    ));
}

#[tokio::test]
async fn a_name_that_is_taken_is_said() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(exists(&server))
        .mount(&server)
        .await;
    let error = client(&server)
        .create_folder(None, "Inbox")
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AlreadyExists);
    assert_eq!(error.service_error().unwrap().status(), 409);
}

#[tokio::test]
async fn a_folder_whose_creation_is_in_doubt_is_not_created_again() {
    for answer in [
        ResponseTemplate::new(502),
        // Created, and the answer cannot be read.
        json(201, "{".into()),
        json(201, "{}".into()),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(answer)
            .expect(1)
            .mount(&server)
            .await;
        let error = client(&server)
            .create_folder(None, "New")
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::OutcomeUnknown, "{error:?}");
    }
}

#[tokio::test]
async fn a_deleted_folder_goes_to_deleted_items_under_a_free_name() {
    let server = MockServer::start().await;
    // Deleted Items has a "2025" and a "2025 (3)"; beside the folder there is a "2025 (2)".
    Mock::given(method("GET"))
        .and(path(FOLDER))
        .respond_with(folder_answer(200, "2025", &server))
        .expect(1)
        .mount(&server)
        .await;
    let moves = AtomicUsize::new(0);
    let answers = [
        exists(&server),
        exists(&server),
        folder_answer(200, "2025 (4)", &server),
    ];
    Mock::given(method("POST"))
        .and(path(format!("{FOLDER}/move")))
        .and(body_json(value!({"destinationId": "deleteditems"})))
        .respond_with(move |_: &Request| answers[moves.fetch_add(1, Ordering::SeqCst)].clone())
        .expect(3)
        .mount(&server)
        .await;
    let (taken, renamed) = (exists(&server), folder_answer(200, "2025 (x)", &server));
    Mock::given(method("PATCH"))
        .and(path(FOLDER))
        .respond_with(move |request: &Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            if body["displayName"] == "2025 (2)" {
                taken.clone()
            } else {
                renamed.clone()
            }
        })
        .expect(3)
        .mount(&server)
        .await;
    let deleted = client(&server).delete_folder(&folder()).await.unwrap();
    assert_eq!(deleted.display_name, "2025 (4)");
}

#[tokio::test]
async fn a_folder_that_finds_no_free_name_keeps_its_own() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(folder_answer(200, "2025", &server))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(exists(&server))
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .respond_with(folder_answer(200, "x", &server))
        .mount(&server)
        .await;
    let error = client(&server).delete_folder(&folder()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AlreadyExists);
    let last = server.received_requests().await.unwrap().pop().unwrap();
    let body: Value = serde_json::from_slice(&last.body).unwrap();
    assert_eq!(body, value!({"displayName": "2025"}));
}

#[tokio::test]
async fn what_is_gone_already_counts_as_deleted() {
    let server = MockServer::start().await;
    let missing = json(404, fixture("error-item-not-found.json", &server));
    for (verb, at) in [
        ("DELETE", "/v1.0/me/outlook/masterCategories/c-1"),
        ("DELETE", "/v1.0/me/inferenceClassification/overrides/o-1"),
    ] {
        Mock::given(method(verb))
            .and(path(at))
            .respond_with(missing.clone())
            .expect(1)
            .mount(&server)
            .await;
    }
    let graph = client(&server);
    graph
        .delete_category(&CategoryId::from_stored("c-1").unwrap())
        .await
        .unwrap();
    graph
        .forget_sender_inference(&SenderInferenceId::from_stored("o-1").unwrap())
        .await
        .unwrap();
}

#[tokio::test]
async fn the_category_list_is_read_and_changed() {
    let server = MockServer::start().await;
    let list = "/v1.0/me/outlook/masterCategories";
    let travel = |color: &str| value!({"id": "c-9", "displayName": "Travel", "color": color});
    Mock::given(method("GET"))
        .and(path(list))
        .respond_with(json(200, fixture("categories.json", &server)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(list))
        .and(body_json(
            value!({"displayName": "Travel", "color": "preset9"}),
        ))
        .respond_with(json(201, travel("preset9").to_string()))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(format!("{list}/c-9")))
        .and(body_json(value!({"color": "none"})))
        .respond_with(json(200, travel("None").to_string()))
        .expect(1)
        .mount(&server)
        .await;
    let graph = client(&server);
    let categories = graph.categories().await.unwrap();
    assert_eq!(categories.len(), 2);
    assert_eq!(categories[0].name, "Red category");
    assert_eq!(categories[0].color, CategoryColor::preset(0).unwrap());
    assert_eq!(categories[1].color, CategoryColor::NONE);
    let made = graph
        .create_category(" Travel ", CategoryColor::preset(9).unwrap())
        .await
        .unwrap();
    assert_eq!(made.color.number(), Some(9));
    let plain = graph
        .recolor_category(&made.id, CategoryColor::NONE)
        .await
        .unwrap();
    assert_eq!(plain.color, CategoryColor::NONE);
    assert!(matches!(
        graph.create_category("", CategoryColor::NONE).await,
        Err(GraphError::InvalidInput(_))
    ));
}

#[tokio::test]
async fn a_senders_mail_is_sent_to_focused_or_other() {
    let server = MockServer::start().await;
    let list = "/v1.0/me/inferenceClassification/overrides";
    Mock::given(method("GET"))
        .and(path(list))
        .respond_with(json(200, fixture("sender-inferences.json", &server)))
        .mount(&server)
        .await;
    let person = value!({"name": "Alex Example", "address": "alex@example.com"});
    // Setting it twice is once, so a busy server is asked again.
    Mock::given(method("POST"))
        .and(path(list))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(list))
        .and(body_json(
            value!({"classifyAs": "other", "senderEmailAddress": person}),
        ))
        .respond_with(json(
            201,
            value!({"id": "o-2", "classifyAs": "other", "senderEmailAddress": person}).to_string(),
        ))
        .expect(1)
        .mount(&server)
        .await;
    let graph = client(&server);
    let known = graph.sender_inferences().await.unwrap();
    assert_eq!(known.len(), 1);
    assert_eq!(known[0].inference, Inference::Focused);
    assert_eq!(known[0].sender.address, "sam@example.com");
    let alex = Mailbox {
        name: "Alex Example".into(),
        address: "alex@example.com".into(),
    };
    let set = graph
        .set_sender_inference(&alex, Inference::Other)
        .await
        .unwrap();
    assert_eq!((set.id.as_str(), set.sender), ("o-2", alex));
}

#[tokio::test]
async fn automatic_replies_are_read_and_set() {
    let server = MockServer::start().await;
    let setting: Value = serde_json::from_str(&fixture("automatic-replies.json", &server)).unwrap();
    Mock::given(method("GET"))
        .and(path("/v1.0/me/mailboxSettings/automaticRepliesSetting"))
        .respond_with(json(200, setting.to_string()))
        .mount(&server)
        .await;
    let graph = client(&server);
    let mut replies = graph.automatic_replies().await.unwrap();
    assert_eq!(replies.outside, OutsideAudience::Contacts);
    assert!(replies.inside_reply.contains("Back on Monday."));
    let ReplyPeriod::Between { start, end } = replies.period.clone() else {
        panic!("{replies:?}")
    };
    assert_eq!((start.local(), end.zone()), ("2026-12-24T18:00:00", "UTC"));

    replies.period = ReplyPeriod::Off;
    let mut kept = setting;
    kept["status"] = value!("disabled");
    Mock::given(method("PATCH"))
        .and(path("/v1.0/me/mailboxSettings"))
        .and(body_json(value!({"automaticRepliesSetting": {
            "status": "disabled",
        }})))
        .respond_with(json(
            200,
            value!({"automaticRepliesSetting": kept}).to_string(),
        ))
        .expect(1)
        .mount(&server)
        .await;
    // What stays as it is does not go along.
    let off = AutomaticRepliesChange {
        period: Some(ReplyPeriod::Off),
        ..AutomaticRepliesChange::default()
    };
    assert_eq!(graph.change_automatic_replies(&off).await.unwrap(), replies);
    let long = AutomaticRepliesChange {
        outside_reply: Some("x".repeat(2 * 1024 * 1024)),
        ..AutomaticRepliesChange::default()
    };
    for bad in [long, AutomaticRepliesChange::default()] {
        assert!(matches!(
            graph.change_automatic_replies(&bad).await,
            Err(GraphError::InvalidInput(_))
        ));
    }
}

#[tokio::test]
async fn an_answer_with_the_changed_replies_alone_is_not_taken_for_all() {
    for left_out in ["internalReplyMessage", "externalReplyMessage"] {
        let server = MockServer::start().await;
        let mut setting: Value =
            serde_json::from_str(&fixture("automatic-replies.json", &server)).unwrap();
        setting.as_object_mut().unwrap().remove(left_out);
        Mock::given(method("PATCH"))
            .respond_with(json(
                200,
                value!({"automaticRepliesSetting": setting}).to_string(),
            ))
            .mount(&server)
            .await;
        let change = AutomaticRepliesChange {
            outside: Some(OutsideAudience::Nobody),
            ..AutomaticRepliesChange::default()
        };
        let answer = client(&server).change_automatic_replies(&change).await;
        assert!(
            matches!(answer, Err(GraphError::UnexpectedResponse { .. })),
            "{left_out}"
        );
    }
}

#[tokio::test]
async fn the_mailboxs_time_zone_is_read_by_either_name() {
    for (answer, expected) in [
        (
            value!({"value": "Turkey Standard Time"}),
            Some("Turkey Standard Time"),
        ),
        (value!({"value": "Europe/Oslo"}), Some("Europe/Oslo")),
        (value!({"value": ""}), None),
        (value!({"value": 3}), None),
        (value!({}), None),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1.0/me/mailboxSettings/timeZone"))
            .respond_with(json(200, answer.to_string()))
            .expect(1)
            .mount(&server)
            .await;
        let zone = client(&server).mailbox_time_zone().await.unwrap();
        assert_eq!(zone.as_deref(), expected);
    }
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(json(403, "{}".into()))
        .mount(&server)
        .await;
    assert!(client(&server).mailbox_time_zone().await.is_err());
}

#[tokio::test]
async fn an_answer_without_automatic_replies_is_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(json(200, "{}".into()).set_delay(Duration::from_millis(1)))
        .mount(&server)
        .await;
    assert!(matches!(
        client(&server).automatic_replies().await,
        Err(GraphError::UnexpectedResponse { .. })
    ));
}

/// A folder "2025" under "p" that has to be renamed to get into Deleted Items; its second move is
/// answered with `second`, and a look at it afterwards says it is under `now_under`.
async fn half_deleted(
    second: ResponseTemplate,
    now_under: Option<&str>,
) -> (Result<FolderRecord, GraphError>, Vec<String>) {
    let server = MockServer::start().await;
    let folder_under = |parent: &str| {
        json(
            200,
            value!({"id": FOLDER_ID, "displayName": "2025", "parentFolderId": parent}).to_string(),
        )
    };
    let looks = AtomicUsize::new(0);
    let (before, after) = (
        folder_under("p"),
        now_under.map_or_else(|| ResponseTemplate::new(403), folder_under),
    );
    Mock::given(method("GET"))
        .respond_with(move |_: &Request| {
            if looks.fetch_add(1, Ordering::SeqCst) == 0 {
                before.clone()
            } else {
                after.clone()
            }
        })
        .mount(&server)
        .await;
    let moves = AtomicUsize::new(0);
    let taken = exists(&server);
    Mock::given(method("POST"))
        .respond_with(move |_: &Request| {
            if moves.fetch_add(1, Ordering::SeqCst) == 0 {
                taken.clone()
            } else {
                second.clone()
            }
        })
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .respond_with(folder_under("p"))
        .mount(&server)
        .await;
    let answer = client(&server).delete_folder(&folder()).await;
    let requests = server.received_requests().await.unwrap();
    let names = requests
        .iter()
        .filter(|request| request.method.as_str() == "PATCH")
        .map(|request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            body["displayName"].as_str().unwrap().to_owned()
        })
        .collect();
    (answer, names)
}

#[tokio::test]
async fn a_folder_that_could_not_be_deleted_gets_its_name_back() {
    // Refused: it is where it was.
    let (answer, names) = half_deleted(ResponseTemplate::new(403), None).await;
    assert_eq!(answer.unwrap_err().kind(), ErrorKind::AccessDenied);
    assert_eq!(names, ["2025 (2)", "2025"]);
    // In doubt, and a look says it is where it was.
    let (answer, names) = half_deleted(ResponseTemplate::new(503), Some("p")).await;
    assert_eq!(answer.unwrap_err().kind(), ErrorKind::ServiceUnavailable);
    assert_eq!(names, ["2025 (2)", "2025"]);
    // In doubt, and nobody can say: it may be in Deleted Items under this name.
    let (answer, names) = half_deleted(ResponseTemplate::new(503), None).await;
    assert_eq!(answer.unwrap_err().kind(), ErrorKind::OutcomeUnknown);
    assert_eq!(names, ["2025 (2)"]);
    // In doubt, and a look says it is in Deleted Items.
    let (answer, names) = half_deleted(ResponseTemplate::new(503), Some("bin")).await;
    assert_eq!(answer.unwrap().parent_id, FolderId::from_stored("bin"));
    assert_eq!(names, ["2025 (2)"]);
}
