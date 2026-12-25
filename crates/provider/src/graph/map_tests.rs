//! Tests of the mapping, on records as the Graph client reads them from an answer.

use std::time::{Duration, SystemTime};

use my_mail_auth::AccessToken;
use my_mail_graph::{
    AccessTokens, GraphClient, GraphConfig, GraphEndpoint, MessageId, TokenUnavailable,
};
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, ResponseTemplate, matchers};

use super::*;

struct Tokens;

impl AccessTokens for Tokens {
    fn access_token(&self) -> impl Future<Output = Result<AccessToken, TokenUnavailable>> + Send {
        let expires = SystemTime::now() + Duration::from_secs(3600);
        std::future::ready(Ok(AccessToken::new("fake-token".to_owned(), expires)))
    }

    fn reject(&self, _refused: &AccessToken) -> impl Future<Output = ()> + Send {
        std::future::ready(())
    }
}

/// A Graph client whose server gives `item` to every question.
async fn answering(item: &Value) -> (MockServer, GraphClient<Tokens>) {
    let server = MockServer::start().await;
    Mock::given(matchers::any())
        .respond_with(ResponseTemplate::new(200).set_body_json(item))
        .mount(&server)
        .await;
    let base = url::Url::parse(&format!("{}/v1.0", server.uri())).unwrap();
    let config = GraphConfig::default().with_endpoint(GraphEndpoint::at(base).unwrap());
    let client = GraphClient::new(config, Tokens).unwrap();
    (server, client)
}

/// Whether a record says the message is in a folder other than `folder`.
fn placed_elsewhere(record: &MessageRecord, folder: &graph::FolderId) -> bool {
    let place = place(record).map(crate::Whereabouts::Folder);
    crate::is_elsewhere(place.as_ref(), &folder_id(folder).unwrap())
}

async fn message_record(item: Value) -> MessageRecord {
    let (_server, client) = answering(&item).await;
    let id = MessageId::from_stored("m1").unwrap();
    client.fetch_message(&id).await.unwrap().unwrap()
}

async fn folder_record(item: Value) -> FolderRecord {
    let (_server, client) = answering(&item).await;
    let id = graph::FolderId::from_stored("f1").unwrap();
    client.fetch_folder(&id).await.unwrap().unwrap()
}

/// A message with every field the store keeps.
fn full() -> Value {
    json!({
        "@odata.type": "#microsoft.graph.eventMessageRequest",
        "id": "m1",
        "parentFolderId": "f1",
        "subject": "Lunch",
        "bodyPreview": "At noon?",
        "from": {"emailAddress": {"name": "Ada", "address": "ada@example.com"}},
        "sender": {"emailAddress": {"name": "Desk", "address": "desk@example.com"}},
        "toRecipients": [{"emailAddress": {"name": "Me", "address": "me@example.com"}}],
        "ccRecipients": [{"emailAddress": {"name": "", "address": "cc@example.com"}}],
        "receivedDateTime": "1970-01-01T00:00:03Z",
        "sentDateTime": "1970-01-01T00:00:02Z",
        "lastModifiedDateTime": "1970-01-01T00:00:01Z",
        "isRead": true,
        "isDraft": false,
        "hasAttachments": true,
        "flag": {"flagStatus": "flagged"},
        "importance": "high",
        "inferenceClassification": "other",
        "conversationId": "c1",
        "categories": []
    })
}

fn with(mut item: Value, changes: &Value) -> Value {
    for (name, value) in changes.as_object().unwrap() {
        item[name] = value.clone();
    }
    item
}

fn without(mut item: Value, field: &str) -> Value {
    item.as_object_mut().unwrap().remove(field).unwrap();
    item
}

fn person(name: &str, address: &str) -> Mailbox {
    Mailbox {
        name: DisplayName::new(name),
        address: ClaimedAddress::new(address),
    }
}

#[tokio::test]
async fn a_whole_message_keeps_every_field() {
    let record = message_record(full()).await;
    assert!(is_whole(&record));
    let expected = RemoteMessage {
        server_id: "m1".parse().unwrap(),
        conversation: Some("c1".parse().unwrap()),
        from: Some(person("Ada", "ada@example.com")),
        sender: Some(person("Desk", "desk@example.com")),
        to: vec![person("Me", "me@example.com")],
        cc: vec![person("", "cc@example.com")],
        subject: Subject::new("Lunch"),
        preview: Preview::new("At noon?"),
        received_at: Timestamp::from_unix_millis(3_000),
        sent_at: Some(Timestamp::from_unix_millis(2_000)),
        read: true,
        draft: false,
        flag: FlagStatus::Flagged,
        flag_dates: None,
        categories: vec![],
        importance: Importance::High,
        has_attachments: true,
        meeting: Some(MeetingMessage::Request),
        classification: Classification::Other,
        size: None,
        protection: None,
    };
    assert_eq!(message(&record).unwrap(), expected);
}

#[tokio::test]
async fn a_message_without_a_received_time_takes_the_next_best() {
    let cases = [
        (json!({}), 3_000),
        (json!({"receivedDateTime": null}), 2_000),
        (
            json!({"receivedDateTime": null, "sentDateTime": null}),
            1_000,
        ),
        (
            json!({"receivedDateTime": null, "sentDateTime": null, "lastModifiedDateTime": null}),
            0,
        ),
    ];
    for (changes, millis) in cases {
        let record = message_record(with(full(), &changes)).await;
        let received = message(&record).unwrap().received_at;
        assert_eq!(received, Timestamp::from_unix_millis(millis), "{changes}");
    }
}

#[tokio::test]
async fn nothing_and_the_unknown_have_a_meaning() {
    let record = message_record(json!({
        "@odata.type": "#microsoft.graph.somethingNew",
        "id": "m1",
        "subject": null,
        "bodyPreview": null,
        "from": null,
        "conversationId": null,
        "flag": {"flagStatus": "pinned"},
        "importance": "urgent",
        "inferenceClassification": "important"
    }))
    .await;
    let message = message(&record).unwrap();
    assert_eq!(message.subject, Subject::default());
    assert_eq!(message.preview, Preview::default());
    assert_eq!((message.from, message.sender), (None, None));
    assert_eq!((message.to, message.cc), (Vec::new(), Vec::new()));
    assert_eq!(message.conversation, None);
    assert_eq!(message.meeting, None);
    assert_eq!(message.flag, FlagStatus::NotFlagged);
    assert_eq!(message.importance, Importance::Normal);
    assert_eq!(message.classification, Classification::Focused);
}

#[tokio::test]
async fn every_state_has_its_counterpart() {
    let read =
        async |changes: Value| message(&message_record(with(full(), &changes)).await).unwrap();
    let complete = read(json!({"flag": {"flagStatus": "complete"}})).await;
    assert_eq!(complete.flag, FlagStatus::Complete);
    assert_eq!(
        read(json!({"importance": "low"})).await.importance,
        Importance::Low
    );
    for (kind, meeting) in [
        ("eventMessageResponse", Some(MeetingMessage::Response)),
        ("eventMessage", Some(MeetingMessage::Notice)),
        ("message", None),
    ] {
        let kind = format!("#microsoft.graph.{kind}");
        assert_eq!(read(json!({"@odata.type": kind})).await.meeting, meeting);
    }
}

#[tokio::test]
async fn a_patch_has_the_fields_that_came_and_no_others() {
    let nothing = message_record(json!({"id": "m1"})).await;
    assert_eq!(patch(&nothing), MessagePatch::default());

    let some = message_record(json!({
        "id": "m1", "isRead": true, "from": null, "sentDateTime": null, "receivedDateTime": null
    }))
    .await;
    let expected = MessagePatch {
        read: Some(true),
        from: Some(None),
        sent_at: Some(None),
        // A message always has a received time: `null` leaves the stored one.
        received_at: None,
        ..MessagePatch::default()
    };
    assert_eq!(patch(&some), expected);

    let record = message_record(full()).await;
    let whole = message(&record).unwrap();
    let expected = MessagePatch {
        conversation: Some(whole.conversation),
        from: Some(whole.from),
        sender: Some(whole.sender),
        to: Some(whole.to),
        cc: Some(whole.cc),
        subject: Some(whole.subject),
        preview: Some(whole.preview),
        received_at: Some(whole.received_at),
        sent_at: Some(whole.sent_at),
        read: Some(true),
        draft: Some(false),
        flag: Some(whole.flag),
        flag_dates: Some(whole.flag_dates),
        categories: Some(whole.categories),
        importance: Some(whole.importance),
        has_attachments: Some(true),
        meeting: Some(whole.meeting),
        classification: Some(whole.classification),
    };
    assert_eq!(patch(&record), expected);
}

#[tokio::test]
async fn a_message_is_whole_only_with_every_field_the_store_keeps() {
    for field in [
        "subject",
        "bodyPreview",
        "from",
        "sender",
        "toRecipients",
        "ccRecipients",
        "receivedDateTime",
        "isRead",
        "isDraft",
        "hasAttachments",
        "flag",
        "importance",
        "inferenceClassification",
        "conversationId",
    ] {
        let record = message_record(without(full(), field)).await;
        assert!(!is_whole(&record), "without {field}");
    }
    for field in [
        "@odata.type",
        "parentFolderId",
        "sentDateTime",
        "lastModifiedDateTime",
        "categories",
    ] {
        let record = message_record(without(full(), field)).await;
        assert!(is_whole(&record), "without {field}");
    }
}

#[tokio::test]
async fn a_message_is_elsewhere_only_when_it_says_so() {
    let here = graph::FolderId::from_stored("f1").unwrap();
    let other = graph::FolderId::from_stored("f2").unwrap();
    let record = message_record(full()).await;
    assert!(!placed_elsewhere(&record, &here));
    assert!(placed_elsewhere(&record, &other));
    let silent = message_record(without(full(), "parentFolderId")).await;
    assert!(!placed_elsewhere(&silent, &other));
}

#[tokio::test]
async fn a_folder_is_merged_over_what_is_known() {
    let whole = folder_record(json!({
        "id": "f1", "parentFolderId": "root", "displayName": "Bills",
        "childFolderCount": 0, "unreadItemCount": 2, "totalItemCount": 5, "isHidden": true
    }))
    .await;
    let known = folder(&whole, None, FolderRole::Archive).unwrap();
    let expected = RemoteFolder {
        server_id: "f1".parse().unwrap(),
        parent: Some("root".parse().unwrap()),
        name: FolderName::new("Bills"),
        role: FolderRole::Archive,
        unread: 2,
        total: 5,
        hidden: true,
    };
    assert_eq!(known, expected);

    let update = folder_record(json!({"id": "f1", "unreadItemCount": 0})).await;
    let merged = folder(&update, Some(&known), FolderRole::Archive).unwrap();
    assert_eq!(
        merged,
        RemoteFolder {
            unread: 0,
            ..expected
        }
    );

    // Nothing known and nothing said: an unnamed, empty folder that is shown.
    let bare = folder_record(json!({"id": "f1", "displayName": null})).await;
    let bare = folder(&bare, None, FolderRole::Regular).unwrap();
    assert_eq!(bare.name, FolderName::default());
    assert_eq!((bare.parent, bare.unread, bare.total), (None, 0, 0));
    assert!(!bare.hidden);
}
