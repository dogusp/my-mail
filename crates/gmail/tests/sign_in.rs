//! The sign-in from the browser to a session, against the fake's side of Google.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;
mod session;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use common::{config, count, quick};
use my_mail_auth::RefreshToken;
use my_mail_gmail::fake::{FakeGmail, Fault};
use my_mail_gmail::sign_in::{
    GoogleAccounts, GoogleAuthenticator, GoogleClient, GoogleSession, SignInConfig, SignInError,
    SignInErrorKind, SignInRequest, SignedIn, scope,
};
use my_mail_gmail::{ErrorKind, GmailClient};
use session::{Memory, account};

fn authenticator(gmail: &FakeGmail) -> GoogleAuthenticator {
    let config = SignInConfig::default()
        .with_accounts(gmail.accounts())
        .with_retry(quick());
    GoogleAuthenticator::new(config).unwrap()
}

async fn sign_in(gmail: &FakeGmail) -> SignedIn {
    let request = SignInRequest::mail(gmail.client());
    let pending = authenticator(gmail).start_sign_in(request).await.unwrap();
    let url = pending.authorization_url().clone();
    let (signed_in, page) = tokio::join!(pending.finish(), gmail.approve(&url));
    assert!(page.contains("You can close this tab"), "{page}");
    signed_in.unwrap()
}

fn asked(url: &url::Url, name: &str) -> Option<String> {
    url.query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

#[tokio::test]
async fn an_account_signs_in_and_reads_its_mail() {
    let gmail = FakeGmail::start().await;
    let signed_in = sign_in(&gmail).await;
    assert_eq!(signed_in.account.subject, account().subject);
    assert_eq!(signed_in.account.address, account().address);
    assert!(signed_in.granted.has(scope::GMAIL) && signed_in.granted.has(scope::EMAIL));
    let shown = format!("{signed_in:?}");
    assert!(
        !shown.contains("made-up") && !shown.contains("ada"),
        "{shown}"
    );
    let session = GoogleSession::signed_in(
        authenticator(&gmail),
        gmail.client(),
        signed_in,
        Memory::default(),
    );
    let client = GmailClient::new(config(&gmail), session).unwrap();
    client.profile().await.unwrap();
    // The token of the sign-in was enough.
    assert_eq!(count(&gmail, "refresh_token"), 0);
    gmail.end_access_tokens();
    client.profile().await.unwrap();
    assert_eq!(count(&gmail, "refresh_token"), 1);
    gmail.end_sign_in();
    let error = client.profile().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SignInAgain);
}

#[tokio::test]
async fn the_address_for_the_browser_asks_for_what_is_needed() {
    let gmail = FakeGmail::start().await;
    let authenticator = authenticator(&gmail);
    let request = SignInRequest::mail(gmail.client());
    let new = authenticator.start_sign_in(request.clone()).await.unwrap();
    let url = new.authorization_url();
    assert!(
        asked(url, "redirect_uri")
            .unwrap()
            .starts_with("http://127.0.0.1:")
    );
    assert_eq!(asked(url, "prompt").as_deref(), Some("select_account"));
    assert_eq!(asked(url, "login_hint"), None);
    assert!(!url.as_str().contains("made-up-client-secret"));
    let again = request.with_hint("ada@example.com");
    let pending = authenticator.start_sign_in(again.clone()).await.unwrap();
    let url = pending.authorization_url();
    assert_eq!(asked(url, "login_hint").as_deref(), Some("ada@example.com"));
    assert_eq!(asked(url, "prompt"), None);
    let consent = authenticator
        .start_sign_in(again.with_consent())
        .await
        .unwrap();
    assert_eq!(
        asked(consent.authorization_url(), "prompt").as_deref(),
        Some("consent")
    );
    let shown = format!("{pending:?}");
    assert!(
        !shown.contains("ada@") && !shown.contains("fake.apps"),
        "{shown}"
    );
}

#[tokio::test]
async fn a_permission_that_is_not_ticked_is_named() {
    let gmail = FakeGmail::start().await;
    let request = SignInRequest::mail(gmail.client());
    let authenticator = authenticator(&gmail);
    let pending = authenticator.start_sign_in(request.clone()).await.unwrap();
    let url = pending.authorization_url().clone();
    let without = |left_out: &'static str| move |scope: &str| scope != left_out;
    let (result, _) = tokio::join!(
        pending.finish(),
        gmail.approve_only(&url, without(scope::GMAIL.as_str()))
    );
    let Err(SignInError::PermissionMissing { missing }) = result else {
        panic!("{result:?}")
    };
    assert_eq!(missing, [scope::GMAIL]);
    // The one for the settings is not needed for mail.
    let pending = authenticator.start_sign_in(request).await.unwrap();
    let url = pending.authorization_url().clone();
    let (result, _) = tokio::join!(
        pending.finish(),
        gmail.approve_only(&url, without(scope::GMAIL_SETTINGS.as_str()))
    );
    assert!(!result.unwrap().granted.has(scope::GMAIL_SETTINGS));
}

#[tokio::test]
async fn a_sign_in_can_be_declined_blocked_and_stopped() {
    let gmail = FakeGmail::start().await;
    let authenticator = authenticator(&gmail);
    for (word, kind) in [
        ("access_denied", SignInErrorKind::Declined),
        ("admin_policy_enforced", SignInErrorKind::BlockedByAdmin),
        ("org_internal", SignInErrorKind::ClientRefused),
    ] {
        let request = SignInRequest::mail(gmail.client());
        let pending = authenticator.start_sign_in(request).await.unwrap();
        let url = pending.authorization_url().clone();
        let (result, page) = tokio::join!(pending.finish(), gmail.decline(&url, word));
        assert_eq!(result.unwrap_err().kind(), kind);
        assert!(page.contains("Go back to my-mail"));
    }
    let request = SignInRequest::mail(gmail.client());
    let pending = authenticator.start_sign_in(request).await.unwrap();
    let stopper = pending.stopper();
    let (result, ()) = tokio::join!(pending.finish(), async { stopper.stop() });
    assert!(matches!(result, Err(SignInError::Stopped)));
}

#[tokio::test]
async fn a_client_with_the_wrong_secret_is_refused() {
    let gmail = FakeGmail::start().await;
    let wrong = GoogleClient::pasted(gmail.client().id(), "another").unwrap();
    let error = authenticator(&gmail)
        .refresh(&wrong, &account(), &gmail.signed_in_before(&[scope::GMAIL]))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), SignInErrorKind::ClientRefused);
    assert!(!format!("{error} {error:?}").contains("another"));
}

#[tokio::test]
async fn failures_of_the_token_endpoint_are_sorted() {
    let gmail = FakeGmail::start().await;
    let authenticator = authenticator(&gmail);
    let token = gmail.signed_in_before(&[scope::GMAIL]);
    let refresh = || async {
        authenticator
            .refresh(&gmail.client(), &account(), &token)
            .await
    };
    gmail.fail("POST token", 3, Fault::status(503, ""));
    refresh().await.unwrap();
    gmail.fail("POST token", 4, Fault::status(503, ""));
    assert_eq!(refresh().await.unwrap_err().kind(), SignInErrorKind::Busy);
    gmail.fail("POST token", 1, Fault::throttled(60));
    let Err(SignInError::Busy { retry_after, .. }) = refresh().await else {
        panic!("a long wait is reported")
    };
    assert_eq!(retry_after, Some(Duration::from_mins(1)));
    gmail.fail("POST token", 1, Fault::LostRequest);
    assert_eq!(
        refresh().await.unwrap_err().kind(),
        SignInErrorKind::Offline
    );
    for body in ["<html>", "{}"] {
        gmail.fail("POST token", 1, Fault::Body(body.to_owned()));
        assert_eq!(refresh().await.unwrap_err().kind(), SignInErrorKind::Other);
    }
    gmail.fail("POST token", 1, Fault::status(400, "x"));
    assert_eq!(refresh().await.unwrap_err().kind(), SignInErrorKind::Other);
    let gone = RefreshToken::new("made-up-and-gone".to_owned());
    let error = authenticator
        .refresh(&gmail.client(), &account(), &gone)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), SignInErrorKind::SignInAgain);
}

#[tokio::test]
async fn tokens_for_another_account_are_not_taken() {
    let gmail = FakeGmail::start().await;
    let mut other = account();
    other.subject = "2".to_owned();
    let token = gmail.signed_in_before(&[scope::GMAIL, scope::OPENID]);
    let result = authenticator(&gmail)
        .refresh(&gmail.client(), &other, &token)
        .await;
    assert!(matches!(result, Err(SignInError::AccountMismatch)));
}

#[tokio::test]
async fn revoking_ends_the_sign_in_everywhere() {
    let gmail = FakeGmail::start().await;
    let authenticator = authenticator(&gmail);
    let here = gmail.signed_in_before(&[scope::GMAIL]);
    let elsewhere = gmail.signed_in_before(&[scope::GMAIL]);
    authenticator.revoke(&here).await.unwrap();
    assert!(!gmail.knows(&elsewhere));
    // One that is gone already is no error.
    authenticator.revoke(&here).await.unwrap();
    gmail.fail("POST revoke", 9, Fault::status(503, ""));
    assert!(authenticator.revoke(&here).await.is_err());
}

#[tokio::test]
async fn one_refresh_serves_everybody_who_waits() {
    let gmail = FakeGmail::start().await;
    let session = Arc::new(GoogleSession::new(
        authenticator(&gmail),
        gmail.client(),
        account(),
        gmail.signed_in_before(&[scope::GMAIL]),
        Memory::default(),
    ));
    let waiting: Vec<_> = (0..8)
        .map(|_| {
            let session = Arc::clone(&session);
            tokio::spawn(async move { session.fresh_token().await.unwrap() })
        })
        .collect();
    let mut tokens = Vec::new();
    for task in waiting {
        tokens.push(task.await.unwrap().expose_secret().to_owned());
    }
    tokens.dedup();
    assert_eq!(tokens.len(), 1);
    assert_eq!(count(&gmail, "refresh_token"), 1);
}

#[tokio::test]
async fn a_new_refresh_token_is_kept_even_when_the_keyring_is_locked() {
    let gmail = FakeGmail::start().await;
    gmail.rotate_refresh_tokens();
    let store = Arc::new(Memory::default());
    store.locked.store(true, Ordering::SeqCst);
    let session = GoogleSession::new(
        authenticator(&gmail),
        gmail.client(),
        account(),
        gmail.signed_in_before(&[scope::GMAIL]),
        Arc::clone(&store),
    );
    let client = GmailClient::new(config(&gmail), session).unwrap();
    client.profile().await.unwrap();
    assert_eq!(store.saved.lock().unwrap().len(), 0);
    // The old one no longer works: the new one was kept in memory.
    store.locked.store(false, Ordering::SeqCst);
    gmail.end_access_tokens();
    client.profile().await.unwrap();
    for _ in 0..100 {
        if store.saved.lock().unwrap().len() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let saved = store.saved.lock().unwrap().clone();
    assert_eq!(saved.len(), 1);
    assert!(gmail.knows(&RefreshToken::new(saved[0].clone())));
}

/// Any program on this computer can connect and say nothing.
#[tokio::test]
async fn idle_connections_do_not_keep_the_browser_waiting() {
    let gmail = FakeGmail::start().await;
    let request = SignInRequest::mail(gmail.client());
    let pending = authenticator(&gmail).start_sign_in(request).await.unwrap();
    let url = pending.authorization_url().clone();
    let back: url::Url = asked(&url, "redirect_uri").unwrap().parse().unwrap();
    let mut idle = Vec::new();
    for _ in 0..70 {
        let address = ("127.0.0.1", back.port().unwrap());
        idle.push(tokio::net::TcpStream::connect(address).await.unwrap());
    }
    let start = std::time::Instant::now();
    let (signed_in, _) = tokio::join!(pending.finish(), gmail.approve(&url));
    signed_in.unwrap();
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
}

/// The secret and the code go to Google's address and are carried nowhere else.
#[tokio::test]
async fn no_redirect_of_the_token_endpoint_is_followed() {
    let server = wiremock::MockServer::start().await;
    let elsewhere = format!("{}/elsewhere", server.uri());
    wiremock::Mock::given(wiremock::matchers::path("/token"))
        .respond_with(
            wiremock::ResponseTemplate::new(307).insert_header("location", elsewhere.as_str()),
        )
        .mount(&server)
        .await;
    let accounts = GoogleAccounts::at(server.uri().parse().unwrap()).unwrap();
    let config = SignInConfig::default()
        .with_accounts(accounts)
        .with_retry(quick());
    let authenticator = GoogleAuthenticator::new(config).unwrap();
    let gmail = FakeGmail::start().await;
    let token = gmail.signed_in_before(&[scope::GMAIL]);
    let refreshed = authenticator
        .refresh(&gmail.client(), &account(), &token)
        .await;
    assert!(refreshed.is_err());
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}
