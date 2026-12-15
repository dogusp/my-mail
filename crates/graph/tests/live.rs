//! Live tests against the real Microsoft Graph with the test accounts (the `testing` skill). They
//! are `#[ignore]`d and run only with `MY_MAIL_LIVE=1`:
//!
//! ```text
//! MY_MAIL_LIVE=1 cargo test -p my-mail-graph --test live -- --ignored
//! ```
//!
//! They use the live-test credentials in the Secret Service, stored by
//! `cargo run -p my-mail-auth --example live-sign-in -- work|personal` (docs/DEVELOPMENT.md,
//! "Live tests"). Each creates what it needs in the test mailbox (folders under the Inbox, a
//! draft), all named `my-mail live test …`, checks what the client reads, and deletes it again;
//! leftovers of a crashed run are deleted first. Nothing here prints a name, an address, a
//! subject or a token.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::print_stderr
)]

use std::collections::HashMap;
use std::fmt::Write as _;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use my_mail_auth::{
    AccountIdentity, AuthConfig, Authenticator, CredentialStore, CredentialStoreError,
    LiveTestSlot, RefreshToken, RefreshTokenStore, Session, SignInRegistration,
};
use my_mail_graph::{
    AccessTokens, DeltaLink, ErrorKind, FlagStatus, FolderChange, FolderId, FolderRecord,
    GraphClient, GraphConfig, ItemKind, MessageChange, MessageDelta, MessageField, MessageId,
    MessageRecord, MessageWindow, PageNext, WellKnownFolder, WellKnownFolders,
};
use serde_json::{Value, json};

const PREFIX: &str = "my-mail live test";
const GRAPH: &str = "https://graph.microsoft.com/v1.0";

/// Whether live tests were asked for.
fn live() -> bool {
    let on = std::env::var("MY_MAIL_LIVE").as_deref() == Ok("1");
    if !on {
        eprintln!("live tests run only with MY_MAIL_LIVE=1; skipped");
    }
    on
}

/// Saves the rotated refresh token back into the live-test slot.
struct LiveSlot {
    store: CredentialStore,
    slot: LiveTestSlot,
}

impl RefreshTokenStore for LiveSlot {
    fn save_quietly(
        &self,
        account: &AccountIdentity,
        token: &RefreshToken,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send {
        self.store.save_live_test(self.slot, &account.id, token)
    }
}

type Live = Arc<Session<LiveSlot>>;

async fn session(slot: LiveTestSlot) -> Live {
    let store = CredentialStore::open()
        .await
        .expect("the Secret Service is available");
    let Some((account, refresh)) = store.load_live_test(slot).await.unwrap() else {
        panic!(
            "no {slot} live-test credential: run `cargo run -p my-mail-auth --example live-sign-in -- {slot}` first"
        );
    };
    Arc::new(Session::new(
        Authenticator::new(&AuthConfig::default()).unwrap(),
        SignInRegistration::ours(),
        AccountIdentity {
            id: account,
            username: None,
            display_name: None,
        },
        refresh,
        LiveSlot { store, slot },
    ))
}

/// A unique name for this run's objects.
fn unique() -> String {
    let mut bytes = [0_u8; 6];
    getrandom::fill(&mut bytes).unwrap();
    let suffix = bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    });
    format!("{PREFIX} {suffix}")
}

/// Raw Graph calls the client does not make (creating and deleting test objects).
struct Raw {
    tokens: Live,
    http: reqwest::Client,
}

impl Raw {
    fn new(tokens: Live) -> Self {
        Self {
            tokens,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(60))
                .build()
                .unwrap(),
        }
    }

    async fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Value {
        let token = AccessTokens::access_token(&*self.tokens).await.unwrap();
        let mut request = self
            .http
            .request(method.clone(), format!("{GRAPH}{path}"))
            .bearer_auth(token.expose_secret())
            .header("Prefer", "IdType=\"ImmutableId\"");
        if let Some(body) = body {
            request = request
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(serde_json::to_vec(&body).unwrap());
        }
        let response = request.send().await.unwrap();
        let status = response.status();
        let bytes = response.bytes().await.unwrap();
        assert!(
            status.is_success(),
            "{method} {}: HTTP {status}",
            path.split('?').next().unwrap_or_default()
        );
        if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        }
    }

    async fn post(&self, path: &str, body: Value) -> Value {
        self.call(reqwest::Method::POST, path, Some(body)).await
    }

    async fn patch(&self, path: &str, body: Value) -> Value {
        self.call(reqwest::Method::PATCH, path, Some(body)).await
    }

    async fn get(&self, path: &str) -> Value {
        self.call(reqwest::Method::GET, path, None).await
    }

    async fn delete(&self, path: &str) {
        self.call(reqwest::Method::DELETE, path, None).await;
    }

    /// Deletes the test folders a crashed run left under the Inbox.
    async fn delete_leftover_folders(&self) {
        let children = self
            .get("/me/mailFolders/inbox/childFolders?includeHiddenFolders=true&$select=id,displayName&$top=250")
            .await;
        for folder in children["value"].as_array().unwrap() {
            if folder["displayName"]
                .as_str()
                .unwrap_or_default()
                .starts_with(PREFIX)
            {
                let id = folder["id"].as_str().unwrap();
                self.delete(&format!("/me/mailFolders/{id}")).await;
            }
        }
    }

    /// Deletes the test drafts a crashed run left, for good.
    async fn delete_leftover_drafts(&self) {
        for folder in ["drafts", "deleteditems"] {
            let messages = self
                .get(&format!(
                    "/me/mailFolders/{folder}/messages?$select=id,subject&$top=250"
                ))
                .await;
            for message in messages["value"].as_array().unwrap() {
                if message["subject"]
                    .as_str()
                    .unwrap_or_default()
                    .starts_with(PREFIX)
                {
                    let id = message["id"].as_str().unwrap();
                    self.post(&format!("/me/messages/{id}/permanentDelete"), json!({}))
                        .await;
                }
            }
        }
    }
}

fn client(tokens: &Live, page_size: u32) -> GraphClient<Live> {
    GraphClient::new(
        GraphConfig::default().with_page_size(page_size),
        Arc::clone(tokens),
    )
    .unwrap()
}

/// Applies a round's changes to a folder map, as the sync engine will.
fn apply(folders: &mut HashMap<FolderId, FolderRecord>, changes: Vec<FolderChange>) {
    for change in changes {
        match change {
            FolderChange::Upsert(record) => {
                folders.insert(record.id.clone(), record);
            }
            FolderChange::Removed { id, .. } => {
                folders.remove(&id);
            }
        }
    }
}

/// Runs folder rounds from `link` until `done` holds (Graph's changes arrive with a delay),
/// for at most a minute.
async fn folder_rounds_until(
    graph: &GraphClient<Live>,
    folders: &mut HashMap<FolderId, FolderRecord>,
    link: &mut DeltaLink<FolderChange>,
    done: impl Fn(&HashMap<FolderId, FolderRecord>) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let round = graph.folder_round(Some(link)).await.unwrap();
        apply(folders, round.changes);
        *link = round.delta_link;
        if done(folders) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the change never reached the folder delta"
        );
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

/// Every well-known folder Microsoft documents is asked for; the ones a mail client needs must
/// be there.
async fn well_known(slot: LiveTestSlot, graph: &GraphClient<Live>) -> WellKnownFolders {
    let known = graph
        .well_known_folders(&WellKnownFolder::ALL)
        .await
        .unwrap();
    for folder in [
        WellKnownFolder::Root,
        WellKnownFolder::Inbox,
        WellKnownFolder::Drafts,
        WellKnownFolder::SentItems,
        WellKnownFolder::DeletedItems,
        WellKnownFolder::JunkEmail,
    ] {
        assert!(known.get(folder).is_some(), "{slot}: no {folder:?}");
    }
    let missing: Vec<_> = WellKnownFolder::ALL
        .iter()
        .filter(|folder| known.get(**folder).is_none())
        .collect();
    eprintln!("{slot}: well-known folders this mailbox does not have: {missing:?}");
    known
}

/// The same link with a delta token Microsoft never issued.
fn tampered<T>(link: &DeltaLink<T>) -> DeltaLink<T> {
    let start = link.as_str().split("$deltatoken=").next().unwrap();
    DeltaLink::from_stored(&format!("{start}$deltatoken=AAAAinvalidAAAA")).unwrap()
}

/// Folders: the well-known ones, a whole round, the tree's depth (a folder two levels under the
/// Inbox, made by the test), a hidden folder, a removal, and an invalid delta link.
async fn folders(slot: LiveTestSlot) {
    let tokens = session(slot).await;
    let raw = Raw::new(Arc::clone(&tokens));
    raw.delete_leftover_folders().await;
    let graph = client(&tokens, 100);

    let known = well_known(slot, &graph).await;
    let root = known.get(WellKnownFolder::Root).unwrap().clone();
    let inbox = known.get(WellKnownFolder::Inbox).unwrap().clone();

    let first = graph.folder_round(None).await.unwrap();
    let mut folders = HashMap::new();
    apply(&mut folders, first.changes);
    let mut link = first.delta_link;
    let inbox_record = &folders[&inbox];
    assert_eq!(inbox_record.parent_id.as_ref(), Some(&root));
    assert!(inbox_record.fields.is_complete());
    // The tree is whole: every folder's parent is the root or a folder of the round.
    for record in folders.values() {
        assert!(record.fields.is_complete(), "{slot}: {record:?}");
        let parent = record.parent_id.as_ref().unwrap();
        assert!(
            *parent == root || folders.contains_key(parent),
            "{slot}: a folder whose parent is not in the round: {record:?}"
        );
    }
    for (folder, id) in known.iter() {
        if folder != WellKnownFolder::Root && folders.contains_key(id) {
            eprintln!("{slot}: {folder:?} is in the folder delta");
        }
    }

    // Two levels under the Inbox, and a hidden one.
    let name = unique();
    let parent = raw
        .post(
            "/me/mailFolders/inbox/childFolders",
            json!({ "displayName": name }),
        )
        .await;
    let parent_id = FolderId::from_stored(parent["id"].as_str().unwrap()).unwrap();
    let child = raw
        .post(
            &format!("/me/mailFolders/{}/childFolders", parent_id.as_str()),
            json!({ "displayName": "child" }),
        )
        .await;
    let child_id = FolderId::from_stored(child["id"].as_str().unwrap()).unwrap();
    let hidden = raw
        .post(
            &format!("/me/mailFolders/{}/childFolders", parent_id.as_str()),
            json!({ "displayName": "hidden", "isHidden": true }),
        )
        .await;
    let hidden_id = FolderId::from_stored(hidden["id"].as_str().unwrap()).unwrap();

    folder_rounds_until(&graph, &mut folders, &mut link, |folders| {
        folders.contains_key(&parent_id) && folders.contains_key(&child_id)
    })
    .await;
    assert_eq!(folders[&parent_id].parent_id.as_ref(), Some(&inbox));
    assert_eq!(folders[&parent_id].display_name, name);
    assert_eq!(folders[&child_id].parent_id.as_ref(), Some(&parent_id));
    match folders.get(&hidden_id) {
        Some(record) => {
            assert!(record.hidden);
            eprintln!("{slot}: the folder delta includes hidden folders");
        }
        None => eprintln!("{slot}: the folder delta leaves hidden folders out"),
    }

    // Deleting the parent removes it and what is under it.
    raw.delete(&format!("/me/mailFolders/{}", parent_id.as_str()))
        .await;
    folder_rounds_until(&graph, &mut folders, &mut link, |folders| {
        !folders.contains_key(&parent_id)
    })
    .await;
    if folders.contains_key(&child_id) {
        eprintln!(
            "{slot}: the child of a deleted folder was not reported removed in the same round"
        );
    }

    // A delta link Microsoft does not know is "start again".
    let tampered = tampered(&link);
    let error = graph.folder_round(Some(&tampered)).await.unwrap_err();
    eprintln!("{slot}: an invalid folder delta link: {error}");
    assert_eq!(error.kind(), ErrorKind::DeltaExpired, "{slot}: {error}");
}

/// Applies a page's changes to a message map, as the sync engine will: an update carries at
/// least what changed, so only the fields it carried are written over a stored message.
fn apply_messages(messages: &mut HashMap<MessageId, MessageRecord>, changes: Vec<MessageChange>) {
    for change in changes {
        match change {
            MessageChange::Upsert(record) => {
                let id = record.id.clone();
                match messages.get_mut(&id) {
                    Some(stored) if !record.fields.is_complete() => {
                        if record.fields.contains(MessageField::IsRead) {
                            stored.is_read = record.is_read;
                        }
                        if record.fields.contains(MessageField::Flag) {
                            stored.flag = record.flag;
                        }
                    }
                    _ => {
                        messages.insert(id, *record);
                    }
                }
            }
            MessageChange::Removed { id, .. } => {
                messages.remove(&id);
            }
        }
    }
}

/// Reads a whole message round of a folder, applying it to `messages`.
async fn message_round(
    graph: &GraphClient<Live>,
    first: MessageDelta<'_>,
    messages: &mut HashMap<MessageId, MessageRecord>,
) -> DeltaLink<MessageChange> {
    let mut page = graph.message_delta(first).await.unwrap();
    for _ in 0..1000 {
        apply_messages(messages, page.changes);
        match page.next {
            PageNext::More(next) => {
                page = graph
                    .message_delta(MessageDelta::Next(&next))
                    .await
                    .unwrap();
            }
            PageNext::Done(link) => return link,
        }
    }
    panic!("the message round did not end in 1000 pages");
}

/// One page of the Inbox: every message comes with every field asked for, newest first.
async fn inbox_page(slot: LiveTestSlot, graph: &GraphClient<Live>, inbox: &FolderId) {
    // One page of the Inbox: every message comes with every field asked for.
    let page = graph
        .message_delta(MessageDelta::Start {
            folder: inbox,
            window: MessageWindow::All,
        })
        .await
        .unwrap();
    assert!(page.changes.len() <= 10);
    let mut newest = None;
    for change in &page.changes {
        let MessageChange::Upsert(record) = change else {
            panic!("{slot}: a first round removes nothing")
        };
        assert!(record.fields.is_complete(), "{slot}: {record:?}");
        assert_eq!(record.folder_id.as_ref(), Some(inbox));
        assert!(record.received_at.is_some());
        // Newest first.
        if let (Some(before), Some(now)) = (newest, record.received_at) {
            assert!(before >= now, "{slot}: not newest first");
        }
        newest = record.received_at;
    }
    eprintln!(
        "{slot}: {} messages on the Inbox's first page",
        page.changes.len()
    );
}

/// Messages: a first page of the Inbox, then a draft made by the test through a first round,
/// a change, its removal, and an invalid delta link.
async fn messages(slot: LiveTestSlot) {
    let tokens = session(slot).await;
    let raw = Raw::new(Arc::clone(&tokens));
    raw.delete_leftover_drafts().await;
    let graph = client(&tokens, 10);
    let known = graph
        .well_known_folders(&[WellKnownFolder::Inbox, WellKnownFolder::Drafts])
        .await
        .unwrap();
    let inbox = known.get(WellKnownFolder::Inbox).unwrap().clone();
    let drafts = known.get(WellKnownFolder::Drafts).unwrap().clone();

    inbox_page(slot, &graph, &inbox).await;

    // A draft through a round of the Drafts folder.
    let subject = unique();
    let draft = raw
        .post(
            "/me/messages",
            json!({
                "subject": subject,
                "body": { "contentType": "Text", "content": "my-mail live test" },
                "toRecipients": [{ "emailAddress": { "address": "nobody@example.com" } }]
            }),
        )
        .await;
    let draft_id = MessageId::from_stored(draft["id"].as_str().unwrap()).unwrap();
    let mut messages = HashMap::new();
    let mut link = message_round(
        &graph,
        MessageDelta::Start {
            folder: &drafts,
            window: MessageWindow::All,
        },
        &mut messages,
    )
    .await;
    let deadline = Instant::now() + Duration::from_secs(60);
    while !messages.contains_key(&draft_id) {
        assert!(
            Instant::now() < deadline,
            "{slot}: the draft never reached the delta"
        );
        tokio::time::sleep(Duration::from_secs(3)).await;
        link = message_round(&graph, MessageDelta::Resume(&link), &mut messages).await;
    }
    let record = &messages[&draft_id];
    assert!(record.is_draft);
    assert_eq!(record.subject, subject);
    assert_eq!(record.kind, ItemKind::Message);
    assert_eq!(record.folder_id.as_ref(), Some(&drafts));
    assert_eq!(record.to.len(), 1);
    assert_eq!(record.to[0].address, "nobody@example.com");
    assert_eq!(record.sent_at, None);

    // A change made elsewhere arrives in the next round.
    raw.patch(
        &format!("/me/messages/{}", draft_id.as_str()),
        json!({ "flag": { "flagStatus": "flagged" } }),
    )
    .await;
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        link = message_round(&graph, MessageDelta::Resume(&link), &mut messages).await;
        if messages[&draft_id].flag == FlagStatus::Flagged {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "{slot}: the flag never reached the delta"
        );
        tokio::time::sleep(Duration::from_secs(3)).await;
    }

    // Deleted: it leaves the folder.
    raw.delete(&format!("/me/messages/{}", draft_id.as_str()))
        .await;
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        link = message_round(&graph, MessageDelta::Resume(&link), &mut messages).await;
        if !messages.contains_key(&draft_id) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "{slot}: the removal never reached the delta"
        );
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    // Deleting moved it to Deleted Items with the same (immutable) id: delete it for good.
    raw.post(
        &format!("/me/messages/{}/permanentDelete", draft_id.as_str()),
        json!({}),
    )
    .await;

    // A delta link Microsoft does not know is "start again".
    let tampered = tampered(&link);
    let error = graph
        .message_delta(MessageDelta::Resume(&tampered))
        .await
        .unwrap_err();
    eprintln!("{slot}: an invalid message delta link: {error}");
    assert_eq!(error.kind(), ErrorKind::DeltaExpired, "{slot}: {error}");
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the work test account (live-sign-in work)"]
async fn live_folders_work() {
    if live() {
        folders(LiveTestSlot::Work).await;
    }
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the personal test account (live-sign-in personal)"]
async fn live_folders_personal() {
    if live() {
        folders(LiveTestSlot::Personal).await;
    }
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the work test account (live-sign-in work)"]
async fn live_messages_work() {
    if live() {
        messages(LiveTestSlot::Work).await;
    }
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the personal test account (live-sign-in personal)"]
async fn live_messages_personal() {
    if live() {
        messages(LiveTestSlot::Personal).await;
    }
}
