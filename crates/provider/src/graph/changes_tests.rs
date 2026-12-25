//! Tests of a sender's Focused/Other choice, against a server that answers as Microsoft's.

use std::marker::Send;
use std::time::{Duration, SystemTime};

use my_mail_auth::AccessToken;
use my_mail_graph::{GraphConfig, GraphEndpoint, TokenUnavailable};
use my_mail_model::{ClaimedAddress, Mailbox};
use serde_json::json;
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

/// The rule of a sender is found however the address is written, and never that of one that only looks like it: it would be deleted.
#[tokio::test]
async fn a_rule_is_found_by_its_senders_address() {
    let server = MockServer::start().await;
    let rule = |id: &str, address: &str| json!({"id": id, "classifyAs": "other", "senderEmailAddress": {"name": "Jo", "address": address}});
    let rules = json!({"value": [
        rule("plain", "jo@munchen.example"),
        rule("own", "jo@xn--mnchen-3ya.example"),
        rule("kim", "kim@example.com")
    ]});
    let list = "/v1.0/me/inferenceClassification/overrides";
    Mock::given(matchers::method("GET"))
        .and(matchers::path(list))
        .respond_with(ResponseTemplate::new(200).set_body_json(rules))
        .mount(&server)
        .await;
    Mock::given(matchers::method("DELETE"))
        .and(matchers::path(format!("{list}/own")))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let base = url::Url::parse(&format!("{}/v1.0", server.uri())).unwrap();
    let config = GraphConfig::default().with_endpoint(GraphEndpoint::at(base).unwrap());
    let graph = GraphClient::new(config, Tokens).unwrap();
    let work = |address: &str, look_first| SenderWork {
        sender: Mailbox {
            name: "Jo".into(),
            address: ClaimedAddress::new(address),
        },
        wanted: None,
        look_first,
    };
    let written = "Jo@m\u{fc}nchen.example";
    let had = send_sender(&graph, &work(written, true)).await.unwrap();
    assert_eq!(had, SenderResult::Had(Some(Classification::Other)));
    let done = send_sender(&graph, &work(written, false)).await.unwrap();
    assert_eq!(done, SenderResult::Done);
    // A Kelvin sign is no "k": there is no rule to delete.
    let lookalike = work("\u{212a}im@example.com", true);
    let had = send_sender(&graph, &lookalike);
    assert_eq!(had.await.unwrap(), SenderResult::Had(None));
}
