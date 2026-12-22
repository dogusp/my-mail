//! Live test of the server's search with the test accounts (the `testing` skill). `#[ignore]`d; it
//! runs only with `MY_MAIL_LIVE=1`:
//!
//! ```text
//! MY_MAIL_LIVE=1 cargo test -p my-mail-graph --test live_search -- --ignored
//! ```
//!
//! It makes a draft in the test mailbox, waits until the server's search finds it by each kind of
//! expression my-mail writes, and deletes it for good. Nothing here prints a name, an address, a
//! subject or a token.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::print_stderr
)]

mod live_support;

use std::sync::Arc;
use std::time::{Duration, Instant};

use live_support::{Live, Raw, client, live, session, unique};
use my_mail_auth::LiveTestSlot;
use my_mail_graph::{FolderId, GraphClient, MessageId};
use serde_json::json;

/// Asks until the message is found: a new one is in the server's index after a while.
async fn finds(
    graph: &GraphClient<Live>,
    expression: &str,
    folder: Option<&FolderId>,
    id: &MessageId,
) {
    let search = format!("\"{}\"", expression.replace('"', "\\\""));
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let found = graph.search_messages(&search, folder).await.unwrap();
        if found.messages.iter().any(|message| message.id == *id) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "an expression never found the draft: {}",
            expression.split(':').next().unwrap()
        );
        tokio::time::sleep(Duration::from_secs(4)).await;
    }
}

async fn search(slot: LiveTestSlot) {
    let tokens = session(slot).await;
    let raw = Raw::new(Arc::clone(&tokens));
    raw.delete_leftover_drafts().await;
    let graph = client(&tokens, 100);
    // One word nobody else's mail has, letters and digits only.
    let word: String = unique()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let draft = raw
        .post(
            "/me/messages",
            json!({
                "subject": unique(),
                "body": {"contentType": "text", "content": format!("Before {word} after")},
                "toRecipients": [{"emailAddress": {"address": "nobody@example.com"}}],
            }),
        )
        .await;
    let id = MessageId::from_stored(draft["id"].as_str().unwrap()).unwrap();
    let folder = FolderId::from_stored(draft["parentFolderId"].as_str().unwrap()).unwrap();
    let start = &word[..word.len() - 2];
    for (expression, folder) in [
        (format!("{word}*"), None),
        (format!("{start}*"), None),
        (format!("{start}*"), Some(&folder)),
        (format!("{word}* AND to:\"nobody@example.com\""), None),
        (format!("{word}* NOT hasAttachments:true"), None),
        (format!("{word}* AND size:1..10000000"), None),
    ] {
        finds(&graph, &expression, folder, &id).await;
    }
    let nothing = graph
        .search_messages(&format!("\"{word}* AND hasAttachments:true\""), None)
        .await
        .unwrap();
    assert_eq!(nothing.messages.len(), 0);
    raw.post(
        &format!("/me/messages/{}/permanentDelete", id.as_str()),
        json!({}),
    )
    .await;
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the work test account (live-sign-in work)"]
async fn live_search_work() {
    if live() {
        search(LiveTestSlot::Work).await;
    }
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the personal test account (live-sign-in personal)"]
async fn live_search_personal() {
    if live() {
        search(LiveTestSlot::Personal).await;
    }
}
