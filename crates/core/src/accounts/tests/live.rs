//! Live tests of the core's accounts against the real Microsoft identity platform and Microsoft
//! Graph (the `testing` skill). They are `#[ignore]`d and run only with `MY_MAIL_LIVE=1`:
//!
//! ```text
//! MY_MAIL_LIVE=1 cargo test -p my-mail-core --lib live -- --ignored
//! ```
//!
//! The refresh tests use the test accounts' live-test credentials in the Secret Service, stored by
//! `cargo run -p my-mail-auth --example live-sign-in -- work|personal` (docs/DEVELOPMENT.md,
//! "Live tests"); the rotated refresh token is written back to the slot. The account manager runs
//! over a temporary database with the slot's account in it, exactly as the app runs it. Nothing
//! here prints an address or a token.

use std::sync::Arc;
use std::time::Duration;

use my_mail_auth::{
    AccountIdentity, AccountSecret, Ask, AuthConfig, Authenticator, CredentialStore,
    CredentialStoreError, KeyEntry, LiveTestSlot, RefreshToken,
};
use my_mail_model::{AccountKind, AppRegistration, DisplayName, Identity, IdentityKey, NewAccount};
use my_mail_store::Store;
use secrecy::SecretString;
use tokio::sync::mpsc;

use super::support::{FakeBrowser, FakeVault};
use crate::Event;
use crate::accounts::manager::{Input, writes_lock};
use crate::accounts::ports::Vault;
use crate::accounts::tokens::{Shared, TokenError};
use crate::accounts::{AccountSummary, assemble};
use crate::event::{EventSink, Events};
use crate::status::StatusCell;

fn live() -> bool {
    let on = std::env::var("MY_MAIL_LIVE").as_deref() == Ok("1");
    if !on {
        eprintln!("live tests run only with MY_MAIL_LIVE=1; skipped");
    }
    on
}

/// The keyring as the manager sees it, backed by one live-test slot: the slot's account is the
/// only one it knows.
struct Slot {
    store: CredentialStore,
    which: LiveTestSlot,
    account: IdentityKey,
}

impl Vault for Slot {
    async fn load_secret(
        &self,
        _: &Identity,
    ) -> Result<Option<AccountSecret>, CredentialStoreError> {
        std::future::ready(()).await;
        unreachable!("the live tests sign in at Microsoft")
    }

    async fn save_secret(
        &self,
        _: &Identity,
        _: &AccountSecret,
    ) -> Result<(), CredentialStoreError> {
        std::future::ready(()).await;
        unreachable!("the live tests sign in at Microsoft")
    }

    async fn save_secret_quietly(
        &self,
        account: &Identity,
        secret: &AccountSecret,
    ) -> Result<(), CredentialStoreError> {
        self.save_secret(account, secret).await
    }

    async fn save(
        &self,
        account: &AccountIdentity,
        token: &RefreshToken,
    ) -> Result<(), CredentialStoreError> {
        assert_eq!(account.id, self.account, "only the slot's account is saved");
        self.store
            .save_live_test(self.which, &account.id, token)
            .await
    }

    async fn save_quietly(
        &self,
        account: &AccountIdentity,
        token: &RefreshToken,
    ) -> Result<(), CredentialStoreError> {
        self.save(account, token).await
    }

    async fn load(
        &self,
        account: &IdentityKey,
    ) -> Result<Option<RefreshToken>, CredentialStoreError> {
        Ok(self
            .store
            .load_live_test(self.which)
            .await?
            .filter(|(stored, _)| stored == account)
            .map(|(_, token)| token))
    }

    async fn delete(&self, _account: &Identity, _ask: Ask) -> Result<(), CredentialStoreError> {
        panic!("the live tests never delete the slot");
    }

    async fn save_passphrase(
        &self,
        _: KeyEntry,
        _: &SecretString,
        _: Ask,
    ) -> Result<(), CredentialStoreError> {
        std::future::ready(()).await;
        unreachable!("the live tests have no keys")
    }

    async fn load_passphrase(
        &self,
        _: KeyEntry,
        _: Ask,
    ) -> Result<Option<SecretString>, CredentialStoreError> {
        std::future::ready(()).await;
        unreachable!("the live tests have no keys")
    }

    async fn delete_passphrase(&self, _: KeyEntry, _: Ask) -> Result<(), CredentialStoreError> {
        std::future::ready(()).await;
        unreachable!("the live tests have no keys")
    }

    async fn check(&self) -> Result<(), CredentialStoreError> {
        if self.store.is_locked().await? {
            Err(CredentialStoreError::Locked)
        } else {
            Ok(())
        }
    }

    async fn unlock(&self) -> Result<(), CredentialStoreError> {
        self.store.unlock().await
    }
}

/// A manager over a temporary database holding one account with `identity`.
async fn manager<V: Vault>(
    identity: IdentityKey,
    vault: V,
) -> (
    tempfile::TempDir,
    Arc<Shared<V>>,
    AccountSummary,
    Events,
    mpsc::UnboundedSender<Input>,
    tokio::task::JoinHandle<()>,
) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).await.unwrap();
    store
        .add_account(NewAccount::microsoft(
            identity,
            // The slot keeps no address; this one is only the sign-in page's hint.
            "live-test@example.invalid".parse().unwrap(),
            DisplayName::new("Live test"),
            AppRegistration::MyMail,
        ))
        .await
        .unwrap();
    let (needs_tx, needs_rx) = mpsc::unbounded_channel();
    let shared = Arc::new(Shared::new(
        Authenticator::new(&AuthConfig::default()).unwrap(),
        Arc::new(vault),
        writes_lock(),
        needs_tx,
    ));
    let (event_tx, event_rx) = mpsc::unbounded_channel();
    let opened = assemble(
        store,
        Arc::clone(&shared),
        needs_rx,
        FakeBrowser::default(),
        tokio::sync::watch::channel(my_mail_sync::Connectivity::Unknown).1,
        EventSink::new(event_tx),
        StatusCell::default(),
    )
    .await
    .unwrap();
    let account = opened.initial[0].clone();
    let run = tokio::spawn(opened.run);
    (
        dir,
        shared,
        account,
        Events::new(event_rx),
        opened.inputs,
        run,
    )
}

async fn stop(inputs: &mpsc::UnboundedSender<Input>, run: tokio::task::JoinHandle<()>) {
    let (reply, done) = tokio::sync::oneshot::channel();
    inputs.send(Input::Shutdown(reply)).unwrap();
    done.await.unwrap();
    run.await.unwrap();
}

async fn graph_me(access: &my_mail_auth::AccessToken) -> String {
    let body = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap()
        .get("https://graph.microsoft.com/v1.0/me?$select=id")
        .bearer_auth(access.expose_secret())
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .await
        .unwrap();
    let me: serde_json::Value = serde_json::from_slice(&body).unwrap();
    me["id"].as_str().unwrap().to_owned()
}

/// The core's token service refreshes the slot's account, the token works on Graph, many callers
/// share it, and the rotated refresh token is saved.
async fn refresh(slot: LiveTestSlot, kind: AccountKind) {
    let store = CredentialStore::open()
        .await
        .expect("the Secret Service is available");
    let Some((identity, before)) = store.load_live_test(slot).await.unwrap() else {
        panic!(
            "no {slot} live-test credential: run `cargo run -p my-mail-auth --example live-sign-in -- {slot}` first"
        );
    };
    assert_eq!(
        identity.kind(),
        kind,
        "the {slot} slot holds the wrong kind"
    );
    let vault = Slot {
        store,
        which: slot,
        account: identity,
    };
    let (_dir, shared, account, _events, inputs, run) = manager(identity, vault).await;
    assert_eq!(account.kind, kind);
    let tokens = shared.tokens(account.id).unwrap();
    let callers: Vec<_> = (0..4)
        .map(|_| {
            let tokens = tokens.clone();
            tokio::spawn(async move { tokens.access_token().await })
        })
        .collect();
    let mut access = Vec::new();
    for caller in callers {
        access.push(caller.await.unwrap().unwrap_or_else(|error| {
            panic!("{slot}: {error} (run live-sign-in {slot} again if it expired)")
        }));
    }
    let all_same = access
        .iter()
        .all(|token| token.expose_secret() == access[0].expose_secret());
    assert!(all_same, "one refresh served every caller");
    let id = graph_me(&access[0]).await;
    if kind == AccountKind::WorkOrSchool {
        assert_eq!(id.parse(), Ok(identity.object_id));
    }
    stop(&inputs, run).await;
    let store = CredentialStore::open().await.unwrap();
    let (_, after) = store.load_live_test(slot).await.unwrap().unwrap();
    assert!(
        after.expose_secret() != before.expose_secret(),
        "the rotated refresh token was saved to the slot"
    );
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the work test account (live-sign-in work)"]
async fn live_core_refresh_work() {
    if live() {
        refresh(LiveTestSlot::Work, AccountKind::WorkOrSchool).await;
    }
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the personal test account (live-sign-in personal)"]
async fn live_core_refresh_personal() {
    if live() {
        refresh(LiveTestSlot::Personal, AccountKind::Personal).await;
    }
}

/// A refresh token Microsoft does not know marks the account "needs sign-in again" and the list
/// says so: Microsoft's real answer is classified the way the fake platform's is. Needs no
/// account.
#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the internet"]
async fn live_core_a_refused_refresh_token_needs_a_new_sign_in() {
    if !live() {
        return;
    }
    let identity = IdentityKey {
        tenant_id: my_mail_model::TenantId::PERSONAL_ACCOUNTS,
        object_id: "00000000-0000-0000-0000-00000000c0de".parse().unwrap(),
    };
    let vault = FakeVault::default();
    vault.put(identity, "not-a-refresh-token-microsoft-issued");
    let (_dir, shared, account, mut events, inputs, run) = manager(identity, vault).await;
    let tokens = shared.tokens(account.id).unwrap();
    assert!(matches!(
        tokens.access_token().await,
        Err(TokenError::SignInAgain)
    ));
    let event = tokio::time::timeout(Duration::from_secs(10), events.recv())
        .await
        .unwrap()
        .unwrap();
    let Event::Accounts(list) = event else {
        panic!("expected the list, got {event:?}");
    };
    assert!(list[0].needs_sign_in);
    stop(&inputs, run).await;
}
