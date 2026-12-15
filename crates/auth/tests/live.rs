//! Live tests against the real Microsoft identity platform and Microsoft Graph (the `testing`
//! skill). They are `#[ignore]`d and run only with `MY_MAIL_LIVE=1`:
//!
//! ```text
//! MY_MAIL_LIVE=1 cargo test -p my-mail-auth --test live -- --ignored
//! ```
//!
//! Two of them need no account and check my-mail's own registration and Microsoft's error answers.
//! The others use the test accounts' live-test credentials in the Secret Service, stored by
//! `cargo run -p my-mail-auth --example live-sign-in -- work|personal` (docs/DEVELOPMENT.md,
//! "Live tests"). Nothing here prints an address or a token.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::future::Future;
use std::time::Duration;

use my_mail_auth::{
    AccessToken, AccountIdentity, AuthConfig, AuthErrorKind, Authenticator, CredentialStore,
    CredentialStoreError, LiveTestSlot, OUR_CLIENT_ID, RefreshToken, RefreshTokenStore, Session,
    SignInRegistration,
};
use my_mail_model::{AccountKind, IdentityKey, ObjectId};
use uuid::Uuid;

/// Whether live tests were asked for. Without `MY_MAIL_LIVE=1` an ignored test run by accident
/// says so and does nothing.
fn live() -> bool {
    let on = std::env::var("MY_MAIL_LIVE").as_deref() == Ok("1");
    if !on {
        eprintln!("live tests run only with MY_MAIL_LIVE=1; skipped");
    }
    on
}

fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

/// Asks for a device code for `client_id` at `audience` and returns Microsoft's `AADSTS` codes
/// (none when a device code was issued). The device-code endpoint is the one place that tells,
/// without an account, whether Microsoft knows an app: the authorisation page shows the sign-in
/// form for any client id.
async fn device_code_answer(audience: &str, client_id: &str) -> Vec<u64> {
    let response = http()
        .post(format!(
            "https://login.microsoftonline.com/{audience}/oauth2/v2.0/devicecode"
        ))
        .form(&[("client_id", client_id), ("scope", "openid offline_access")])
        .send()
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    if body.get("device_code").is_some() {
        return Vec::new();
    }
    body["error_codes"]
        .as_array()
        .map(|codes| codes.iter().filter_map(serde_json::Value::as_u64).collect())
        .unwrap_or_default()
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the internet"]
async fn live_our_registration_is_known_for_work_and_personal_accounts() {
    if !live() {
        return;
    }
    // "Application not found in the directory" and "no tenant-identifying information": what an
    // unknown client id gets. A made-up id is the control that this check can fail.
    let unknown = [700_016, 50059];
    let made_up = "0f0e0d0c-0b0a-4909-8807-060504030201";
    for audience in ["organizations", "consumers"] {
        let control = device_code_answer(audience, made_up).await;
        assert!(
            control.iter().any(|code| unknown.contains(code)),
            "{audience}: control got {control:?}"
        );
        let ours = device_code_answer(audience, &OUR_CLIENT_ID.to_string()).await;
        assert!(
            !ours.iter().any(|code| unknown.contains(code)),
            "{audience}: Microsoft does not know my-mail's registration: {ours:?}"
        );
    }
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the internet"]
async fn live_a_refused_refresh_has_microsofts_error_shape() {
    if !live() {
        return;
    }
    let authenticator = Authenticator::new(&AuthConfig::default()).unwrap();
    let account = IdentityKey {
        tenant_id: "aaaabbbb-0000-cccc-1111-dddd2222eeee".parse().unwrap(),
        object_id: ObjectId::from_bytes(1_u128.to_be_bytes()).unwrap(),
    };
    let error = authenticator
        .refresh(
            &SignInRegistration::ours(),
            &account,
            &RefreshToken::new("not-a-real-refresh-token".to_owned()),
        )
        .await
        .unwrap_err();
    assert_eq!(
        error.kind(),
        AuthErrorKind::SignInAgain,
        "{}",
        error.technical_details()
    );
    let details = error.server_error().unwrap();
    assert_eq!(details.error(), "invalid_grant");
    assert_eq!(details.http_status(), Some(400));
    assert_ne!(details.codes(), &[] as &[u32]);
    assert!(
        details
            .description()
            .is_some_and(|text| text.starts_with("AADSTS"))
    );
    assert!(
        details
            .trace_id()
            .is_some_and(|id| id.parse::<Uuid>().is_ok())
    );
    assert!(
        details
            .correlation_id()
            .is_some_and(|id| id.parse::<Uuid>().is_ok())
    );
    assert!(details.timestamp().is_some());
}

/// Saves the rotated refresh token back into the live-test slot.
struct LiveSlot {
    store: CredentialStore,
    slot: LiveTestSlot,
}

impl RefreshTokenStore for LiveSlot {
    /// The live tests run on the owner's unlocked desktop session; the slot's save may prompt
    /// there, unlike an account's background save.
    fn save_quietly(
        &self,
        account: &AccountIdentity,
        token: &RefreshToken,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send {
        self.store.save_live_test(self.slot, &account.id, token)
    }
}

/// Asks Microsoft Graph who the token belongs to (`/me`, its id only).
async fn graph_me(access: &AccessToken) -> String {
    let me = http()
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
    let me: serde_json::Value = serde_json::from_slice(&me).unwrap();
    me["id"].as_str().unwrap().to_owned()
}

/// Refreshes the slot's account through a [`Session`], uses the access token on Microsoft Graph,
/// checks the rotated refresh token was saved, and then that the old refresh token still works:
/// Microsoft does not revoke a refresh token when it rotates it, which is what keeps an account
/// signed in when saving the new one fails (`Session::access_token`).
async fn refresh_and_use(slot: LiveTestSlot) {
    let store = CredentialStore::open()
        .await
        .expect("the Secret Service is available");
    let Some((account, refresh)) = store.load_live_test(slot).await.unwrap() else {
        panic!(
            "no {slot} live-test credential: run `cargo run -p my-mail-auth --example live-sign-in -- {slot}` first"
        );
    };
    match slot {
        LiveTestSlot::Work => assert_eq!(
            account.kind(),
            AccountKind::WorkOrSchool,
            "the work slot holds a personal account"
        ),
        LiveTestSlot::Personal => assert_eq!(
            account.kind(),
            AccountKind::Personal,
            "the personal slot holds a work account"
        ),
    }
    let identity = AccountIdentity {
        id: account,
        username: None,
        display_name: None,
    };
    let authenticator = Authenticator::new(&AuthConfig::default()).unwrap();
    let session = Session::new(
        authenticator.clone(),
        SignInRegistration::ours(),
        identity,
        refresh.clone(),
        LiveSlot { store, slot },
    );
    let access = session.access_token().await.unwrap_or_else(|error| {
        panic!(
            "{slot}: {:?}: {error} (run live-sign-in {slot} again if it expired)",
            error.kind()
        )
    });
    // The same token again from memory (compared without ever printing a token).
    let again = session.access_token().await.unwrap();
    let same = again.expose_secret() == access.expose_secret();
    assert!(same, "the second call reused the token in memory");
    // The rotated refresh token is saved in the background.
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while session.has_unsaved_refresh_token().await {
        assert!(
            std::time::Instant::now() < deadline,
            "the rotated refresh token was not saved"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // The token works on Graph and belongs to the account.
    let id = graph_me(&access).await;
    if account.kind() == AccountKind::WorkOrSchool {
        // For work accounts Graph's id is the object id; personal accounts use another form.
        assert_eq!(id.parse::<ObjectId>(), Ok(account.object_id));
    }

    // Microsoft rotated the refresh token and the new one is in the keyring.
    let store = CredentialStore::open().await.unwrap();
    let (stored_account, stored) = store.load_live_test(slot).await.unwrap().unwrap();
    assert_eq!(stored_account, account);
    assert!(
        stored.expose_secret() != refresh.expose_secret(),
        "the refresh token was rotated and saved"
    );

    // The old refresh token still works after the rotation, and its access token too. What it
    // brings back is dropped: the slot keeps the newest token.
    let from_old = authenticator
        .refresh(&SignInRegistration::ours(), &account, &refresh)
        .await
        .unwrap_or_else(|error| {
            panic!(
                "{slot}: the old refresh token was refused after the rotation: {:?}: {error}",
                error.kind()
            )
        });
    assert_eq!(graph_me(&from_old.access).await, id);
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the work test account (live-sign-in work)"]
async fn live_refresh_work() {
    if live() {
        refresh_and_use(LiveTestSlot::Work).await;
    }
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the personal test account (live-sign-in personal)"]
async fn live_refresh_personal() {
    if live() {
        refresh_and_use(LiveTestSlot::Personal).await;
    }
}
