//! What the live test files share: the test accounts' sessions and raw Graph calls for what the
//! client does not do (making and deleting test objects). Nothing here prints a name, an address,
//! a subject or a token.

#![allow(dead_code, reason = "each live test file uses a different part")]

use std::fmt::Write as _;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use my_mail_auth::{
    AccountIdentity, AuthConfig, Authenticator, CredentialStore, CredentialStoreError,
    LiveTestSlot, RefreshToken, RefreshTokenStore, Session, SignInRegistration,
};
use my_mail_graph::{AccessTokens, GraphClient, GraphConfig};
use serde_json::{Value, json};
use url::Url;

pub(crate) const PREFIX: &str = "my-mail live test";
pub(crate) const GRAPH: &str = "https://graph.microsoft.com/v1.0";

/// Whether live tests were asked for.
pub(crate) fn live() -> bool {
    let on = std::env::var("MY_MAIL_LIVE").as_deref() == Ok("1");
    if !on {
        eprintln!("live tests run only with MY_MAIL_LIVE=1; skipped");
    }
    on
}

/// Saves the rotated refresh token back into the live-test slot.
pub(crate) struct LiveSlot {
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

pub(crate) type Live = Arc<Session<LiveSlot>>;

pub(crate) async fn session(slot: LiveTestSlot) -> Live {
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
pub(crate) fn unique() -> String {
    let mut bytes = [0_u8; 6];
    getrandom::fill(&mut bytes).unwrap();
    let suffix = bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    });
    format!("{PREFIX} {suffix}")
}

/// Raw Graph calls the client does not make (creating and deleting test objects).
pub(crate) struct Raw {
    tokens: Live,
    http: reqwest::Client,
}

impl Raw {
    pub(crate) fn new(tokens: Live) -> Self {
        Self {
            tokens,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(60))
                .build()
                .unwrap(),
        }
    }

    pub(crate) async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> Value {
        let (status, bytes) = self.answer(&method, path, body).await;
        assert!(
            status.is_success(),
            "{method} {}: HTTP {status}",
            path.split('?')
                .next()
                .unwrap_or_default()
                .split('/')
                .map(|part| if part.len() > 32 { "{id}" } else { part })
                .collect::<Vec<_>>()
                .join("/")
        );
        if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        }
    }

    /// What Graph says to a `GET`, a refusal too.
    pub(crate) async fn status(&self, path: &str) -> u16 {
        let (status, _) = self.answer(&reqwest::Method::GET, path, None).await;
        status.as_u16()
    }

    async fn answer(
        &self,
        method: &reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> (reqwest::StatusCode, Vec<u8>) {
        let url = Url::parse(&format!("{GRAPH}{path}")).unwrap();
        my_mail_auth::guard::local_only(&url);
        let token = AccessTokens::access_token(&*self.tokens).await.unwrap();
        let mut request = self
            .http
            .request(method.clone(), url)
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
        (status, bytes.to_vec())
    }

    pub(crate) async fn post(&self, path: &str, body: Value) -> Value {
        self.call(reqwest::Method::POST, path, Some(body)).await
    }

    pub(crate) async fn patch(&self, path: &str, body: Value) -> Value {
        self.call(reqwest::Method::PATCH, path, Some(body)).await
    }

    pub(crate) async fn get(&self, path: &str) -> Value {
        self.call(reqwest::Method::GET, path, None).await
    }

    pub(crate) async fn delete(&self, path: &str) {
        self.call(reqwest::Method::DELETE, path, None).await;
    }

    /// Deletes a folder and what is in it for good, wherever it is now.
    pub(crate) async fn delete_folder_for_good(&self, id: &str) {
        self.post(&format!("/me/mailFolders/{id}/permanentDelete"), json!({}))
            .await;
    }

    /// Deletes the test folders a crashed run left, under the Inbox or already in Deleted Items.
    pub(crate) async fn delete_leftover_folders(&self) {
        for place in ["inbox", "deleteditems"] {
            let children = self
                .get(&format!(
                    "/me/mailFolders/{place}/childFolders?includeHiddenFolders=true&$select=id,displayName&$top=250"
                ))
                .await;
            for folder in children["value"].as_array().unwrap() {
                if folder["displayName"]
                    .as_str()
                    .unwrap_or_default()
                    .starts_with(PREFIX)
                {
                    self.delete_folder_for_good(folder["id"].as_str().unwrap())
                        .await;
                }
            }
        }
    }

    /// Deletes the test drafts a crashed run left, for good.
    pub(crate) async fn delete_leftover_drafts(&self) {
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

pub(crate) fn client(tokens: &Live, page_size: u32) -> GraphClient<Live> {
    GraphClient::new(
        GraphConfig::default().with_page_size(page_size),
        Arc::clone(tokens),
    )
    .unwrap()
}
