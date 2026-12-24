//! Live tests of the engine against the real Microsoft Graph with the test accounts (the
//! `testing` skill). They are `#[ignore]`d and run only with `MY_MAIL_LIVE=1`:
//!
//! ```text
//! MY_MAIL_LIVE=1 cargo test -p my-mail-sync --test live -- --ignored
//! ```
//!
//! They use the live-test credentials in the Secret Service, stored by
//! `cargo run -p my-mail-auth --example live-sign-in -- work|personal` (docs/DEVELOPMENT.md,
//! "Live tests"). Each syncs the whole test mailbox into a temporary store, then creates what it
//! needs (a folder under the Inbox with a subfolder, drafts), all named `my-mail live test …`,
//! moves and changes it, checks what the store holds, and deletes it for good; leftovers of a
//! crashed run are deleted first. Nothing here prints a name, an address, a subject or a token.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::print_stderr
)]

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::{Duration, Instant};

use my_mail_auth::{
    AccountIdentity, AuthConfig, Authenticator, CredentialStore, CredentialStoreError,
    LiveTestSlot, RefreshToken, RefreshTokenStore, Session, SignInRegistration,
};
use my_mail_graph::{AccessTokens, GraphClient, GraphConfig};
use my_mail_model::{
    AccountId, AppRegistration, DisplayName, Folder, FolderRole, Grouping, ListScope, ListView,
    MessageSummary, NewAccount,
};
use my_mail_store::{Store, WindowStart};
use my_mail_sync::{Activity, Connectivity, Engine, Notice, Parts, SyncConfig};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

const PREFIX: &str = "my-mail live test sync";
const GRAPH: &str = "https://graph.microsoft.com/v1.0";

/// How long a test mailbox may take to sync the first time.
const FIRST_SYNC: Duration = Duration::from_mins(10);

/// How long a change may take to reach the delta rounds (Microsoft's are not immediate).
const CHANGE: Duration = Duration::from_mins(2);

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

/// A test mailbox: raw calls for what the engine does not do, and the engine over a store.
struct Live {
    tokens: Arc<Session<LiveSlot>>,
    http: reqwest::Client,
    store: Store,
    _dir: tempfile::TempDir,
    account: AccountId,
    _network: watch::Sender<Connectivity>,
    engine: Engine,
    notices: mpsc::UnboundedReceiver<(AccountId, Notice)>,
}

impl Live {
    async fn start(slot: LiveTestSlot) -> Self {
        let credentials = CredentialStore::open()
            .await
            .expect("the Secret Service is available");
        let Some((identity, refresh)) = credentials.load_live_test(slot).await.unwrap() else {
            panic!(
                "no {slot} live-test credential: run `cargo run -p my-mail-auth --example live-sign-in -- {slot}` first"
            );
        };
        let tokens = Arc::new(Session::new(
            Authenticator::new(&AuthConfig::default()).unwrap(),
            SignInRegistration::ours(),
            AccountIdentity {
                id: identity,
                username: None,
                display_name: None,
            },
            refresh,
            LiveSlot {
                store: credentials,
                slot,
            },
        ));
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .unwrap();
        delete_leftovers(&tokens, &http).await;

        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        let account = store
            .add_account(NewAccount::microsoft(
                identity,
                "live-test@example.com".parse().unwrap(),
                DisplayName::new(""),
                AppRegistration::MyMail,
            ))
            .await
            .unwrap()
            .id;
        let network = watch::Sender::new(Connectivity::Unknown);
        let (sender, notices) = mpsc::unbounded_channel();
        let engine = Engine::start(Parts {
            account,
            mailbox: GraphClient::new(GraphConfig::default(), Arc::clone(&tokens))
                .unwrap()
                .into(),
            store: store.clone(),
            network: network.subscribe(),
            notices: sender,
            opened: None,
            config: SyncConfig::default(),
        });
        Self {
            tokens,
            http,
            store,
            _dir: dir,
            account,
            _network: network,
            engine,
            notices,
        }
    }

    async fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Value {
        call(&self.tokens, &self.http, method, path, body).await
    }

    async fn post(&self, path: &str, body: Value) -> Value {
        self.call(reqwest::Method::POST, path, Some(body)).await
    }

    /// Waits until the engine says the account is up to date.
    async fn up_to_date(&mut self, patience: Duration) {
        let wait = async {
            loop {
                let (_, notice) = self.notices.recv().await.unwrap();
                match notice {
                    Notice::Status(status) => match status.activity {
                        Activity::UpToDate => return,
                        Activity::Problem { kind, details, .. } => panic!("{kind:?}: {details}"),
                        Activity::NeedsSignIn => panic!("the live-test sign-in is refused"),
                        _ => {}
                    },
                    Notice::SignInAgain { .. } => panic!("the live-test sign-in is refused"),
                    _ => {}
                }
            }
        };
        tokio::time::timeout(patience, wait)
            .await
            .expect("up to date in time");
    }

    /// Refreshes until `check` holds.
    async fn until(&mut self, what: &str, check: impl AsyncFn(Store) -> bool) {
        let deadline = Instant::now() + CHANGE;
        while !check(self.store.clone()).await {
            assert!(Instant::now() < deadline, "never seen: {what}");
            tokio::time::sleep(Duration::from_secs(3)).await;
            while self.notices.try_recv().is_ok() {}
            self.engine.refresh();
            self.up_to_date(CHANGE).await;
        }
    }
}

async fn call(
    tokens: &Arc<Session<LiveSlot>>,
    http: &reqwest::Client,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> Value {
    let token = AccessTokens::access_token(&**tokens).await.unwrap();
    let mut request = http
        .request(method.clone(), format!("{GRAPH}{path}"))
        .bearer_auth(token.expose_secret())
        .header("Prefer", "IdType=\"ImmutableId\"");
    if let Some(body) = body {
        request = request
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(serde_json::to_vec(&body).unwrap());
    }
    // The address holds ids of the mailbox: a panic must not print it.
    let response = request
        .send()
        .await
        .map_err(reqwest::Error::without_url)
        .unwrap();
    let status = response.status();
    let bytes = response
        .bytes()
        .await
        .map_err(reqwest::Error::without_url)
        .unwrap();
    assert!(status.is_success(), "{method}: HTTP {status}");
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

/// Deletes what a crashed run left: its folders (with the drafts in them) and its drafts.
async fn delete_leftovers(tokens: &Arc<Session<LiveSlot>>, http: &reqwest::Client) {
    for place in ["inbox", "deleteditems"] {
        for (list, name, one) in [
            ("childFolders", "displayName", "mailFolders"),
            ("messages", "subject", "messages"),
        ] {
            delete_named(tokens, http, place, (list, name, one)).await;
        }
    }
    delete_named(tokens, http, "drafts", ("messages", "subject", "messages")).await;
}

async fn delete_named(
    tokens: &Arc<Session<LiveSlot>>,
    http: &reqwest::Client,
    place: &str,
    (list, name, one): (&str, &str, &str),
) {
    let path = format!("/me/mailFolders/{place}/{list}?$select=id,{name}&$top=250");
    let found = call(tokens, http, reqwest::Method::GET, &path, None).await;
    for item in found["value"].as_array().unwrap() {
        if item[name].as_str().unwrap_or_default().starts_with(PREFIX) {
            let id = item["id"].as_str().unwrap();
            let path = format!("/me/{one}/{id}/permanentDelete");
            call(tokens, http, reqwest::Method::POST, &path, Some(json!({}))).await;
        }
    }
}

/// A unique name for this run's objects.
fn unique() -> String {
    let mut bytes = [0_u8; 6];
    getrandom::fill(&mut bytes).unwrap();
    bytes.iter().fold(format!("{PREFIX} "), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

async fn folder(store: &Store, account: AccountId, server: &str) -> Option<Folder> {
    let folders = store.folders(account).await.unwrap();
    folders
        .into_iter()
        .find(|folder| folder.server_id.as_str() == server)
}

/// The stored message with this server id, in the folder with that one.
async fn message(
    store: &Store,
    account: AccountId,
    server: &str,
    id: &str,
) -> Option<MessageSummary> {
    let folder = folder(store, account, server).await?;
    let mut view = ListView::new(ListScope::Folder(folder.id));
    view.grouping = Grouping::Messages;
    let window = store
        .list_window(view, WindowStart::Offset(0), 1_000)
        .await
        .unwrap();
    window
        .rows
        .into_iter()
        .map(|row| row.message)
        .find(|message| message.server_id.as_str() == id)
}

/// Every well-known folder is there once, and every folder that is shown is stored in full.
async fn assert_complete(slot: LiveTestSlot, store: &Store, account: AccountId) {
    let folders = store.folders(account).await.unwrap();
    let counts = store.account_counts(account).await.unwrap();
    for role in [
        FolderRole::Inbox,
        FolderRole::Drafts,
        FolderRole::SentItems,
        FolderRole::DeletedItems,
        FolderRole::JunkEmail,
    ] {
        assert_eq!(
            folders.iter().filter(|folder| folder.role == role).count(),
            1,
            "{slot}: {role:?}"
        );
    }
    // The server's count of items may include some that are not messages.
    for folder in folders.iter().filter(|folder| !folder.hidden) {
        let stored = counts
            .folders
            .iter()
            .find(|counts| counts.folder == folder.id)
            .unwrap();
        assert!(!stored.from_server, "{slot}: a folder is not complete");
        if stored.total != folder.total {
            eprintln!(
                "{slot}: a folder of {} items has {} messages",
                folder.total, stored.total
            );
        }
    }
}

/// The whole mailbox, then a folder, a subfolder and a draft that are made, changed, moved and
/// deleted.
async fn mailbox(slot: LiveTestSlot) {
    let mut live = Live::start(slot).await;
    let account = live.account;
    live.up_to_date(FIRST_SYNC).await;
    assert_complete(slot, &live.store, account).await;

    let name = unique();
    let made = live
        .post(
            "/me/mailFolders/inbox/childFolders",
            json!({"displayName": name}),
        )
        .await;
    let parent = made["id"].as_str().unwrap().to_owned();
    let made = live
        .post(
            &format!("/me/mailFolders/{parent}/childFolders"),
            json!({"displayName": "child"}),
        )
        .await;
    let child = made["id"].as_str().unwrap().to_owned();
    let draft = live
        .post(
            &format!("/me/mailFolders/{parent}/messages"),
            json!({"subject": name, "body": {"contentType": "text", "content": "live test"},
                   "toRecipients": [{"emailAddress": {"address": "nobody@example.com"}}]}),
        )
        .await;
    let id = draft["id"].as_str().unwrap().to_owned();
    let (at, what, subject) = (&*parent, &*id, &*name);
    live.until("the new draft in the new folder", async |store: Store| {
        message(&store, account, at, what)
            .await
            .is_some_and(|message| message.subject.as_str() == subject && message.draft)
    })
    .await;
    let known = message(&live.store, account, &parent, &id)
        .await
        .unwrap()
        .id;

    let changed = json!({"flag": {"flagStatus": "flagged"}, "importance": "high"});
    live.call(
        reqwest::Method::PATCH,
        &format!("/me/messages/{id}"),
        Some(changed),
    )
    .await;
    live.until("the flag", async |store: Store| {
        message(&store, account, at, what)
            .await
            .is_some_and(|message| message.flag == my_mail_model::FlagStatus::Flagged)
    })
    .await;

    live.post(
        &format!("/me/messages/{id}/move"),
        json!({"destinationId": child}),
    )
    .await;
    let to = &*child;
    live.until("the move", async |store: Store| {
        message(&store, account, to, what).await.is_some()
            && message(&store, account, at, what).await.is_none()
    })
    .await;
    let moved = message(&live.store, account, &child, &id).await.unwrap();
    eprintln!(
        "{slot}: a moved message kept its row: {}",
        moved.id == known
    );
    assert_eq!(moved.subject.as_str(), name, "whole after the move");

    live.post(
        &format!("/me/mailFolders/{parent}/permanentDelete"),
        json!({}),
    )
    .await;
    live.until("the folders gone", async |store: Store| {
        folder(&store, account, at).await.is_none() && folder(&store, account, to).await.is_none()
    })
    .await;
    live.engine.stop().await;
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the work test account"]
async fn a_work_mailbox_is_synced() {
    if live() {
        mailbox(LiveTestSlot::Work).await;
    }
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the personal test account"]
async fn a_personal_mailbox_is_synced() {
    if live() {
        mailbox(LiveTestSlot::Personal).await;
    }
}
