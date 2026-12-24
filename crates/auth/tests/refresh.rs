//! Keeping an account signed in: the refresh token against a fake identity platform, its
//! rotation, the session's access token cache, and every failure on the way.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::future::Future;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use common::{OBJECT, OTHER_OBJECT, Platform, fixture, id_token, json_response, registration};
use my_mail_auth::{
    AccessToken, AccountIdentity, AuthConfig, AuthError, AuthErrorKind, Authenticator,
    CredentialStoreError, IMAP_PERMISSION, IdentityPlatform, RefreshToken, RefreshTokenStore,
    RetryPolicy, Session,
};
use my_mail_model::IdentityKey;
use wiremock::{Mock, ResponseTemplate, matchers};

fn account() -> IdentityKey {
    common::identity_key(OBJECT)
}

fn identity() -> AccountIdentity {
    AccountIdentity {
        id: account(),
        username: Some("person@example.com".to_owned()),
        display_name: None,
    }
}

fn old_token() -> RefreshToken {
    RefreshToken::new("FAKE-REFRESH-TOKEN-1".to_owned())
}

async fn refresh(platform: &Platform) -> Result<my_mail_auth::Tokens, AuthError> {
    platform
        .authenticator()
        .refresh(&registration(), &account(), &old_token())
        .await
}

#[tokio::test]
async fn a_refresh_rotates_the_refresh_token() {
    let platform = Platform::start().await;
    platform
        .answer(json_response(
            200,
            fixture("token-refresh.json", &id_token(OBJECT)),
        ))
        .await;
    let tokens = refresh(&platform).await.unwrap();
    assert_eq!(tokens.access.expose_secret(), "FAKE-ACCESS-TOKEN-2");
    assert_eq!(tokens.refresh.expose_secret(), "FAKE-REFRESH-TOKEN-2");
    let requests = platform.token_requests().await;
    assert_eq!(requests.len(), 1);
    let form = &requests[0];
    assert_eq!(form["grant_type"], "refresh_token");
    assert_eq!(form["refresh_token"], "FAKE-REFRESH-TOKEN-1");
    assert_eq!(form["client_id"], common::CLIENT);
    assert_eq!(
        form["scope"],
        "openid profile offline_access User.Read Mail.ReadWrite Mail.Send \
         MailboxSettings.ReadWrite Calendars.ReadWrite"
    );
    assert_eq!(form.len(), 4);
}

#[tokio::test]
async fn without_a_new_refresh_token_the_old_one_is_kept() {
    let platform = Platform::start().await;
    platform
        .answer(json_response(
            200,
            r#"{"token_type":"Bearer","expires_in":3599,"access_token":"FAKE-ACCESS-TOKEN-2"}"#
                .to_owned(),
        ))
        .await;
    let tokens = refresh(&platform).await.unwrap();
    assert_eq!(tokens.refresh.expose_secret(), "FAKE-REFRESH-TOKEN-1");
    assert_eq!(tokens.granted_scopes, Vec::<String>::new());
}

#[tokio::test]
async fn an_answer_for_another_account_is_refused() {
    let platform = Platform::start().await;
    platform
        .answer(json_response(
            200,
            fixture("token-refresh.json", &id_token(OTHER_OBJECT)),
        ))
        .await;
    assert!(matches!(
        refresh(&platform).await,
        Err(AuthError::AccountMismatch)
    ));
}

#[tokio::test]
async fn refresh_errors_lead_to_their_states() {
    let cases = [
        ("error-70008.json", AuthErrorKind::SignInAgain),
        ("error-50076.json", AuthErrorKind::SignInAgain),
        ("error-65001.json", AuthErrorKind::SignInAgain),
        ("error-53003.json", AuthErrorKind::BlockedByPolicy),
        ("error-7000218.json", AuthErrorKind::Other),
    ];
    for (name, kind) in cases {
        let platform = Platform::start().await;
        platform.answer(json_response(400, fixture(name, ""))).await;
        let error = refresh(&platform).await.unwrap_err();
        assert_eq!(error.kind(), kind, "{name}");
        assert!(
            !error.technical_details().contains("FAKE-REFRESH"),
            "{name}"
        );
        assert_eq!(
            platform.token_requests().await.len(),
            1,
            "{name}: not retried"
        );
    }
}

#[tokio::test]
async fn a_closed_port_is_offline() {
    // A port that is held and that nothing listens on: the connection is refused.
    let closed = tokio::net::TcpSocket::new_v4().unwrap();
    closed.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let port = closed.local_addr().unwrap().port();
    let platform =
        IdentityPlatform::at(format!("http://127.0.0.1:{port}").parse().unwrap()).unwrap();
    let authenticator = Authenticator::new(&AuthConfig::default().with_platform(platform)).unwrap();
    let error = authenticator
        .refresh(&registration(), &account(), &old_token())
        .await
        .unwrap_err();
    assert!(matches!(error, AuthError::Offline(_)), "{error:?}");
    assert_eq!(error.kind(), AuthErrorKind::Offline);
    assert_eq!(
        error.to_string(),
        "Microsoft's sign-in service cannot be reached"
    );
    assert!(
        error.technical_details().contains("Caused by:"),
        "{}",
        error.technical_details()
    );
}

#[tokio::test]
async fn a_name_that_does_not_resolve_is_offline() {
    // `.invalid` never resolves (RFC 6761).
    let platform =
        IdentityPlatform::at("https://login.my-mail-test.invalid".parse().unwrap()).unwrap();
    let authenticator = Authenticator::new(
        &AuthConfig::default()
            .with_platform(platform)
            .with_timeouts(Duration::from_secs(10), Duration::from_secs(20)),
    )
    .unwrap();
    let error = authenticator
        .refresh(&registration(), &account(), &old_token())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), AuthErrorKind::Offline, "{error:?}");
}

#[tokio::test]
async fn an_answer_that_never_comes_times_out() {
    let platform = Platform::start().await;
    platform
        .answer(
            json_response(200, fixture("token-refresh.json", &id_token(OBJECT)))
                .set_delay(Duration::from_secs(10)),
        )
        .await;
    let authenticator = Authenticator::new(
        &platform
            .config()
            .with_timeouts(Duration::from_secs(2), Duration::from_millis(500)),
    )
    .unwrap();
    let started = Instant::now();
    let error = authenticator
        .refresh(&registration(), &account(), &old_token())
        .await
        .unwrap_err();
    assert!(matches!(error, AuthError::Network(_)), "{error:?}");
    assert_eq!(error.kind(), AuthErrorKind::Other);
    assert_eq!(
        error.to_string(),
        "the connection to Microsoft's sign-in service failed"
    );
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn throttling_is_retried_then_reported() {
    let platform = Platform::start().await;
    platform
        .answer(json_response(503, fixture("error-503.json", "")).insert_header("retry-after", "0"))
        .await;
    let error = refresh(&platform).await.unwrap_err();
    // Three attempts (two retries), then Microsoft's own answer.
    assert_eq!(platform.token_requests().await.len(), 3);
    assert!(
        matches!(error, AuthError::Server(ref details) if details.error() == "temporarily_unavailable" && details.http_status() == Some(503)),
        "{error:?}"
    );

    // Without a body that says anything.
    let platform = Platform::start().await;
    platform.answer(ResponseTemplate::new(502)).await;
    let error = refresh(&platform).await.unwrap_err();
    assert!(matches!(
        error,
        AuthError::UnexpectedResponse {
            status: 502,
            problem: "the service is busy or failing"
        }
    ));
    assert_eq!(platform.token_requests().await.len(), 3);

    // No retries at all when the policy says so.
    let platform = Platform::start().await;
    platform.answer(ResponseTemplate::new(429)).await;
    let authenticator = Authenticator::new(&platform.config().with_retry(RetryPolicy::new(
        0,
        Duration::ZERO,
        Duration::ZERO,
    )))
    .unwrap();
    let error = authenticator
        .refresh(&registration(), &account(), &old_token())
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        AuthError::UnexpectedResponse { status: 429, .. }
    ));
    assert_eq!(platform.token_requests().await.len(), 1);
}

#[tokio::test]
async fn a_throttled_request_succeeds_when_the_endpoint_recovers() {
    let platform = Platform::start().await;
    platform.answer_times(2, ResponseTemplate::new(429)).await;
    platform
        .answer(json_response(
            200,
            fixture("token-refresh.json", &id_token(OBJECT)),
        ))
        .await;
    let tokens = refresh(&platform).await.unwrap();
    assert_eq!(tokens.access.expose_secret(), "FAKE-ACCESS-TOKEN-2");
    assert_eq!(platform.token_requests().await.len(), 3);
}

#[tokio::test]
async fn answers_that_are_not_microsofts_are_refused() {
    let huge = format!(
        r#"{{"error":"x","error_description":"{}"}}"#,
        "a".repeat(2 * 1024 * 1024)
    );
    let cases = [
        (json_response(400, huge), 400, "the answer is too large"),
        (
            ResponseTemplate::new(302).insert_header("location", "https://evil.example/"),
            302,
            "the answer is not an OAuth error",
        ),
        (
            ResponseTemplate::new(200).set_body_string("<html>captive portal</html>"),
            200,
            "the token answer is not the expected JSON",
        ),
        (
            ResponseTemplate::new(403).set_body_string("<html>proxy says no</html>"),
            403,
            "the answer is not an OAuth error",
        ),
    ];
    for (response, status, problem) in cases {
        let platform = Platform::start().await;
        platform.answer(response).await;
        let error = refresh(&platform).await.unwrap_err();
        assert!(
            matches!(error, AuthError::UnexpectedResponse { status: s, problem: p } if s == status && p == problem),
            "{error:?}"
        );
        assert_eq!(
            platform.token_requests().await.len(),
            1,
            "a redirect is not followed"
        );
    }
}

/// A store in memory that can be told to fail, or to never finish.
#[derive(Default, Clone)]
struct MemoryStore {
    saved: Arc<Mutex<Vec<String>>>,
    fail: Arc<Mutex<bool>>,
    hang: Arc<Mutex<bool>>,
    attempts: Arc<AtomicUsize>,
}

impl MemoryStore {
    fn saved(&self) -> Vec<String> {
        self.saved.lock().unwrap().clone()
    }

    /// Waits until `n` saves have started.
    async fn attempted(&self, n: usize) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while self.attempts.load(Ordering::SeqCst) < n {
            assert!(Instant::now() < deadline, "no save number {n}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

impl RefreshTokenStore for MemoryStore {
    fn save_quietly(
        &self,
        account: &AccountIdentity,
        token: &RefreshToken,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send {
        assert_eq!(account.id, self::account());
        let hang = *self.hang.lock().unwrap();
        let result = if *self.fail.lock().unwrap() {
            Err(CredentialStoreError::Locked)
        } else {
            if !hang {
                self.saved
                    .lock()
                    .unwrap()
                    .push(token.expose_secret().to_owned());
            }
            Ok(())
        };
        let attempts = Arc::clone(&self.attempts);
        async move {
            if hang {
                attempts.fetch_add(1, Ordering::SeqCst);
                std::future::pending::<()>().await;
            }
            attempts.fetch_add(1, Ordering::SeqCst);
            result
        }
    }
}

/// The future's output, which must come within five seconds.
async fn within<T>(future: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(5), future)
        .await
        .expect("an answer within five seconds")
}

/// Waits until the session's newest refresh token is in the store.
async fn saved(session: &Session<MemoryStore>) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while session.has_unsaved_refresh_token().await {
        assert!(
            Instant::now() < deadline,
            "the refresh token was never saved"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// A token endpoint that hands out numbered tokens, each valid `lifetime` seconds.
async fn counting_platform(lifetime: u64) -> (Platform, Arc<AtomicUsize>) {
    let platform = Platform::start().await;
    let count = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&count);
    let id = id_token(OBJECT);
    platform
        .answer_with(move |_| {
            let n = counter.fetch_add(1, Ordering::SeqCst) + 1;
            json_response(
                200,
                format!(
                    r#"{{"token_type":"Bearer","expires_in":{lifetime},"access_token":"AT-{n}","refresh_token":"RT-{n}","id_token":"{id}"}}"#
                ),
            )
        })
        .await;
    (platform, count)
}

fn session(platform: &Platform, store: &MemoryStore) -> Session<MemoryStore> {
    Session::new(
        platform.authenticator(),
        registration(),
        identity(),
        old_token(),
        store.clone(),
    )
}

#[tokio::test]
async fn a_session_reuses_a_fresh_access_token() {
    let (platform, count) = counting_platform(3600).await;
    let store = MemoryStore::default();
    let session = session(&platform, &store);
    assert_eq!(session.account(), &identity());
    assert_eq!(session.registration(), &registration());
    let shown = format!("{session:?}");
    assert!(shown.starts_with("Session"), "{shown}");
    assert!(!shown.contains("person@example.com"), "{shown}");
    assert_eq!(
        session.access_token().await.unwrap().expose_secret(),
        "AT-1"
    );
    assert_eq!(
        session.access_token().await.unwrap().expose_secret(),
        "AT-1"
    );
    assert_eq!(count.load(Ordering::SeqCst), 1);
    saved(&session).await;
    assert_eq!(store.saved(), ["RT-1"]);
    // The first refresh used the stored token; none since.
    assert_eq!(
        platform.token_requests().await[0]["refresh_token"],
        "FAKE-REFRESH-TOKEN-1"
    );
}

#[tokio::test]
async fn a_token_within_the_margin_is_replaced_and_the_newest_refresh_token_saved() {
    // Four minutes left is inside the five-minute margin: every call refreshes.
    let (platform, count) = counting_platform(240).await;
    let store = MemoryStore::default();
    let session = session(&platform, &store);
    for n in 1..=3 {
        assert_eq!(
            session.access_token().await.unwrap().expose_secret(),
            format!("AT-{n}")
        );
    }
    assert_eq!(count.load(Ordering::SeqCst), 3);
    saved(&session).await;
    // Saves run in the background: one may be overtaken by the next rotation, but they are saved
    // in order and the newest is saved last.
    let saved = store.saved();
    assert_eq!(saved.last().map(String::as_str), Some("RT-3"));
    assert!(saved.is_sorted(), "{saved:?}");
    let requests = platform.token_requests().await;
    assert_eq!(
        requests[1]["refresh_token"], "RT-1",
        "the rotated token is used next"
    );
    assert_eq!(requests[2]["refresh_token"], "RT-2");
}

#[tokio::test]
async fn concurrent_callers_share_one_refresh() {
    let (platform, count) = counting_platform(3600).await;
    let store = MemoryStore::default();
    let session = Arc::new(session(&platform, &store));
    let mut tasks = Vec::new();
    for _ in 0..16 {
        let session = Arc::clone(&session);
        tasks.push(tokio::spawn(async move {
            session.access_token().await.unwrap()
        }));
    }
    for task in tasks {
        assert_eq!(task.await.unwrap().expose_secret(), "AT-1");
    }
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_rejected_token_is_refreshed_once() {
    let (platform, count) = counting_platform(3600).await;
    let store = MemoryStore::default();
    let session = session(&platform, &store);
    let first = session.access_token().await.unwrap();
    session.reject(&first).await;
    let second = session.access_token().await.unwrap();
    assert_eq!(second.expose_secret(), "AT-2");
    // Rejecting a token that was already replaced changes nothing.
    session.reject(&first).await;
    assert_eq!(
        session.access_token().await.unwrap().expose_secret(),
        "AT-2"
    );
    assert_eq!(count.load(Ordering::SeqCst), 2);
}

/// What the Graph client does (the contract in `Session`'s documentation): send with the
/// session's token; on `401`, reject it and send once more with a new one. Returns the last
/// status.
async fn graph_get(session: &Session<MemoryStore>, url: &str) -> u16 {
    my_mail_auth::guard::local_only(&url.parse().unwrap());
    let http = reqwest::Client::new();
    let send = |token: AccessToken| {
        let request = http.get(url).bearer_auth(token.expose_secret());
        async move { (request.send().await.unwrap().status().as_u16(), token) }
    };
    let (status, token) = send(session.access_token().await.unwrap()).await;
    if status != 401 {
        return status;
    }
    session.reject(&token).await;
    send(session.access_token().await.unwrap()).await.0
}

/// A fake Microsoft Graph `/me` on the platform's server that accepts only `accepted`.
async fn graph(platform: &Platform, accepted: &'static str) -> String {
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/graph/me"))
        .and(matchers::header(
            "authorization",
            format!("Bearer {accepted}").as_str(),
        ))
        .respond_with(ResponseTemplate::new(200))
        .with_priority(1)
        .mount(&platform.server)
        .await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/graph/me"))
        .respond_with(ResponseTemplate::new(401))
        .with_priority(2)
        .mount(&platform.server)
        .await;
    format!("{}/graph/me", platform.server.uri())
}

async fn graph_calls(platform: &Platform) -> usize {
    platform
        .server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|request| request.url.path() == "/graph/me")
        .count()
}

#[tokio::test]
async fn a_token_graph_refuses_while_fresh_by_the_clock_is_refreshed_and_retried_once() {
    // AT-1 is valid for an hour by the clock, but Graph has stopped accepting it (revoked, or the
    // computer's clock is wrong); AT-2 works.
    let (platform, count) = counting_platform(3600).await;
    let url = graph(&platform, "AT-2").await;
    let store = MemoryStore::default();
    let session = session(&platform, &store);
    assert_eq!(graph_get(&session, &url).await, 200);
    assert_eq!(count.load(Ordering::SeqCst), 2, "one refresh after the 401");
    assert_eq!(graph_calls(&platform).await, 2);
    // The new token is kept: the next request needs no refresh.
    assert_eq!(graph_get(&session, &url).await, 200);
    assert_eq!(count.load(Ordering::SeqCst), 2);
    assert_eq!(graph_calls(&platform).await, 3);
}

#[tokio::test]
async fn a_second_401_is_reported_not_retried() {
    let (platform, count) = counting_platform(3600).await;
    let url = graph(&platform, "never").await;
    let store = MemoryStore::default();
    let session = session(&platform, &store);
    assert_eq!(graph_get(&session, &url).await, 401);
    assert_eq!(count.load(Ordering::SeqCst), 2);
    assert_eq!(graph_calls(&platform).await, 2);
}

#[tokio::test]
async fn requests_refused_together_cause_one_refresh() {
    let (platform, count) = counting_platform(3600).await;
    let url = graph(&platform, "AT-2").await;
    let store = MemoryStore::default();
    let session = Arc::new(session(&platform, &store));
    // Every request starts with AT-1 before any of them is refused.
    session.access_token().await.unwrap();
    let mut tasks = Vec::new();
    for _ in 0..8 {
        let session = Arc::clone(&session);
        let url = url.clone();
        tasks.push(tokio::spawn(async move { graph_get(&session, &url).await }));
    }
    for task in tasks {
        assert_eq!(task.await.unwrap(), 200);
    }
    assert_eq!(count.load(Ordering::SeqCst), 2, "one refresh for all eight");
}

#[tokio::test]
async fn a_save_that_never_finishes_holds_nothing_up() {
    let (platform, count) = counting_platform(3600).await;
    let store = MemoryStore::default();
    *store.hang.lock().unwrap() = true;
    let session = session(&platform, &store);
    let first = within(session.access_token()).await.unwrap();
    assert_eq!(first.expose_secret(), "AT-1");
    store.attempted(1).await;
    // The save hangs; the session answers everything at once meanwhile.
    assert!(within(session.has_unsaved_refresh_token()).await);
    assert_eq!(
        within(session.access_token())
            .await
            .unwrap()
            .expose_secret(),
        "AT-1"
    );
    within(session.reject(&first)).await;
    let second = within(session.access_token()).await.unwrap();
    assert_eq!(second.expose_secret(), "AT-2");
    assert_eq!(count.load(Ordering::SeqCst), 2);
    // The stuck save is still the only one; the newest token waits in memory.
    assert_eq!(store.attempts.load(Ordering::SeqCst), 1);
    assert!(session.has_unsaved_refresh_token().await);
    assert_eq!(store.saved(), Vec::<String>::new());
}

#[tokio::test]
async fn a_locked_store_keeps_the_new_token_in_memory_and_the_next_refresh_saves_it() {
    let (platform, _) = counting_platform(240).await;
    let store = MemoryStore::default();
    *store.fail.lock().unwrap() = true;
    let session = session(&platform, &store);
    assert_eq!(
        session.access_token().await.unwrap().expose_secret(),
        "AT-1"
    );
    store.attempted(1).await;
    assert!(session.has_unsaved_refresh_token().await);
    *store.fail.lock().unwrap() = false;
    assert_eq!(
        session.access_token().await.unwrap().expose_secret(),
        "AT-2"
    );
    saved(&session).await;
    assert_eq!(store.saved(), ["RT-2"]);
    assert_eq!(platform.token_requests().await[1]["refresh_token"], "RT-1");
}

#[tokio::test]
async fn an_unsaved_token_is_saved_at_the_next_refresh_even_without_a_rotation() {
    let platform = Platform::start().await;
    // The first answer rotates; the next ones do not.
    platform
        .answer_times(
            1,
            json_response(
                200,
                r#"{"token_type":"Bearer","expires_in":240,"access_token":"AT","refresh_token":"RT-NEW"}"#
                    .to_owned(),
            ),
        )
        .await;
    platform
        .answer(json_response(
            200,
            r#"{"token_type":"Bearer","expires_in":240,"access_token":"AT"}"#.to_owned(),
        ))
        .await;
    let store = MemoryStore::default();
    *store.fail.lock().unwrap() = true;
    let session = session(&platform, &store);
    session.access_token().await.unwrap();
    store.attempted(1).await;
    *store.fail.lock().unwrap() = false;
    session.access_token().await.unwrap();
    saved(&session).await;
    assert_eq!(store.saved(), ["RT-NEW"]);
}

#[tokio::test]
async fn an_unrotated_token_is_not_saved_again() {
    let platform = Platform::start().await;
    platform
        .answer(json_response(
            200,
            r#"{"token_type":"Bearer","expires_in":240,"access_token":"AT"}"#.to_owned(),
        ))
        .await;
    let store = MemoryStore::default();
    let session = session(&platform, &store);
    session.access_token().await.unwrap();
    session.access_token().await.unwrap();
    assert!(!session.has_unsaved_refresh_token().await);
    assert_eq!(store.attempts.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_failed_refresh_keeps_the_session_as_it_was() {
    let platform = Platform::start().await;
    platform
        .answer_times(1, json_response(400, fixture("error-70008.json", "")))
        .await;
    platform
        .answer(json_response(
            200,
            fixture("token-refresh.json", &id_token(OBJECT)),
        ))
        .await;
    let store = MemoryStore::default();
    let session = session(&platform, &store);
    assert_eq!(
        session.access_token().await.unwrap_err().kind(),
        AuthErrorKind::SignInAgain
    );
    assert_eq!(
        session.access_token().await.unwrap().expose_secret(),
        "FAKE-ACCESS-TOKEN-2"
    );
    let requests = platform.token_requests().await;
    assert_eq!(requests[1]["refresh_token"], "FAKE-REFRESH-TOKEN-1");
}

#[tokio::test]
async fn a_session_after_sign_in_starts_with_its_access_token() {
    let (platform, count) = counting_platform(3600).await;
    let tokens = platform
        .authenticator()
        .refresh(&registration(), &account(), &old_token())
        .await
        .unwrap();
    let store = MemoryStore::default();
    let signed_in = my_mail_auth::SignedIn {
        account: identity(),
        registration: registration(),
        tokens,
    };
    let session = Session::signed_in(platform.authenticator(), signed_in, store.clone());
    assert_eq!(
        session.access_token().await.unwrap().expose_secret(),
        "AT-1"
    );
    assert_eq!(count.load(Ordering::SeqCst), 1, "no refresh needed");
    assert!(!session.has_unsaved_refresh_token().await);
}

/// The tests' guard, from the outside: this test runs itself again as a process of its own,
/// which asks a real address (one kept for documentation, which nothing answers) and must not live to tell.
#[tokio::test]
async fn a_test_that_asks_a_real_server_ends_with_an_error() {
    const PROBE: &str = "MY_MAIL_GUARD_PROBE";
    if std::env::var_os(PROBE).is_some() {
        let platform = IdentityPlatform::at("https://192.0.2.1".parse().unwrap()).unwrap();
        let config = AuthConfig::default().with_platform(platform);
        let _ = Authenticator::new(&config)
            .unwrap()
            .refresh(&registration(), &account(), &old_token())
            .await;
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "a_test_that_asks_a_real_server_ends_with_an_error",
        ])
        .env(PROBE, "1")
        .env_remove("MY_MAIL_LIVE")
        .output()
        .unwrap();
    let (out, err) = (
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    assert_eq!(output.status.code(), Some(101), "{out}{err}");
    assert!(err.contains("a test build asked 192.0.2.1"), "{err}");
}

const CONTACTS: &str = "Contacts.ReadWrite";

/// Microsoft's answer when a permission was taken back, with the texts of its documentation.
fn consent_missing() -> wiremock::ResponseTemplate {
    json_response(
        400,
        serde_json::json!({
            "error": "invalid_grant",
            "error_description": "AADSTS65001: The user or administrator has not consented to use the application.",
            "error_codes": [65001],
            "suberror": "consent_required",
        })
        .to_string(),
    )
}

#[tokio::test]
async fn further_permissions_are_asked_for_with_every_new_access_token() {
    let (platform, _) = counting_platform(240).await;
    let store = MemoryStore::default();
    let session = session(&platform, &store)
        .with_further(vec![CONTACTS.to_owned(), "Mail.Send".to_owned()])
        .await;
    session.access_token().await.unwrap();
    session.access_token().await.unwrap();
    assert!(!session.is_further_refused().await);
    for request in platform.token_requests().await {
        // One that every account has is not named twice.
        assert_eq!(
            request["scope"],
            format!("{} {CONTACTS}", my_mail_auth::SCOPES.join(" "))
        );
    }
}

#[tokio::test]
async fn mail_goes_on_when_a_further_permission_was_taken_back() {
    let platform = Platform::start().await;
    platform.answer_times(1, consent_missing()).await;
    let answer = fixture("token-refresh.json", &id_token(OBJECT));
    platform.answer(json_response(200, answer)).await;
    let store = MemoryStore::default();
    let session = session(&platform, &store)
        .with_further(vec![CONTACTS.to_owned()])
        .await;
    let token = session.access_token().await.unwrap();
    assert!(session.is_further_refused().await);
    session.reject(&token).await;
    session.access_token().await.unwrap();
    let asked: Vec<bool> = platform
        .token_requests()
        .await
        .iter()
        .map(|request| request["scope"].contains(CONTACTS))
        .collect();
    assert_eq!(asked, [true, false, false]);
}

#[tokio::test]
async fn an_app_that_was_taken_back_altogether_is_an_error() {
    let platform = Platform::start().await;
    platform.answer(consent_missing()).await;
    let store = MemoryStore::default();
    let session = session(&platform, &store)
        .with_further(vec![CONTACTS.to_owned()])
        .await;
    let error = session.access_token().await.unwrap_err();
    assert_eq!(error.kind(), AuthErrorKind::SignInAgain);
    // Nobody knows yet that it is about the further one.
    assert!(!session.is_further_refused().await);
}

#[tokio::test]
async fn the_token_of_a_sign_in_is_replaced_when_it_lacks_a_permission_the_account_has() {
    for (granted, expected) in [
        ("https://graph.microsoft.com/contacts.readwrite", "AT-1"),
        ("https://graph.microsoft.com/Mail.Send", "AT-2"),
    ] {
        let (platform, _) = counting_platform(3600).await;
        let mut tokens = refresh(&platform).await.unwrap();
        tokens.granted_scopes = vec![granted.to_owned()];
        let signed_in = my_mail_auth::SignedIn {
            account: identity(),
            registration: registration(),
            tokens,
        };
        let session =
            Session::signed_in(platform.authenticator(), signed_in, MemoryStore::default())
                .with_further(vec![CONTACTS.to_owned()])
                .await;
        let token = session.access_token().await.unwrap();
        assert_eq!(token.expose_secret(), expected, "{granted}");
    }
}

fn is_same(one: &AccessToken, other: &AccessToken) -> bool {
    one.expose_secret() == other.expose_secret()
}

/// The answer to a token request that is not for Graph.
fn imap_answer(serial: u32) -> wiremock::ResponseTemplate {
    let answer = serde_json::json!({
        "token_type": "Bearer",
        "scope": IMAP_PERMISSION,
        "expires_in": 3599,
        "ext_expires_in": 3599,
        "access_token": format!("FAKE-IMAP-TOKEN-{serial}"),
        "refresh_token": format!("FAKE-REFRESH-TOKEN-OF-IMAP-{serial}"),
    });
    json_response(200, answer.to_string())
}

#[tokio::test]
async fn the_mail_server_has_an_access_token_of_its_own() {
    let platform = Platform::start().await;
    platform.answer_times(1, imap_answer(1)).await;
    let graph = fixture("token-refresh.json", &id_token(OBJECT));
    platform.answer_times(1, json_response(200, graph)).await;
    platform.answer(imap_answer(2)).await;
    let store = MemoryStore::default();
    let session = session(&platform, &store)
        .with_further(vec![IMAP_PERMISSION.to_owned()])
        .await;
    let first = session.imap_token().await.unwrap();
    assert_eq!(first.expose_secret(), "FAKE-IMAP-TOKEN-1");
    assert!(is_same(&session.imap_token().await.unwrap(), &first));
    let graph = session.access_token().await.unwrap();
    assert!(!is_same(&graph, &first));
    // Refused at one of them, the other's stays.
    session.reject(&first).await;
    assert!(is_same(&session.access_token().await.unwrap(), &graph));
    let second = session.imap_token().await.unwrap();
    assert_eq!(second.expose_secret(), "FAKE-IMAP-TOKEN-2");
    let asked = platform.token_requests().await;
    let scopes: Vec<&str> = asked.iter().map(|form| form["scope"].as_str()).collect();
    let imap = format!("{IMAP_PERMISSION} offline_access");
    // A token is for one resource: neither names the other's.
    assert_eq!(scopes, [&imap, &my_mail_auth::SCOPES.join(" "), &imap]);
    // One refresh token for both, each time the one that came last.
    assert_eq!(asked[1]["refresh_token"], "FAKE-REFRESH-TOKEN-OF-IMAP-1");
    assert_ne!(asked[2]["refresh_token"], asked[1]["refresh_token"]);
}

#[tokio::test]
async fn both_tokens_are_never_renewed_at_once() {
    let platform = Platform::start().await;
    let slow = imap_answer(1).set_delay(Duration::from_millis(200));
    platform.answer_times(1, slow).await;
    let graph = fixture("token-refresh.json", &id_token(OBJECT));
    platform.answer(json_response(200, graph)).await;
    let store = MemoryStore::default();
    let session = session(&platform, &store);
    let (imap, graph) = tokio::join!(session.imap_token(), session.access_token());
    imap.unwrap();
    graph.unwrap();
    let asked = platform.token_requests().await;
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[1]["refresh_token"], "FAKE-REFRESH-TOKEN-OF-IMAP-1");
}

#[tokio::test]
async fn a_refused_mail_server_leaves_graph_alone() {
    let interaction = serde_json::json!({
        "error": "interaction_required",
        "error_description": "AADSTS50076: Due to a configuration change made by your administrator, you must use multi-factor authentication.",
        "error_codes": [50076],
    });
    for answer in [
        consent_missing(),
        json_response(400, interaction.to_string()),
    ] {
        let platform = Platform::start().await;
        platform.answer_times(1, answer).await;
        let graph = fixture("token-refresh.json", &id_token(OBJECT));
        platform.answer(json_response(200, graph)).await;
        let store = MemoryStore::default();
        let session = session(&platform, &store);
        let error = session.imap_token().await.unwrap_err();
        assert!(error.needs_permission(), "{error:?}");
        session.access_token().await.unwrap();
        assert!(!session.is_further_refused().await);
    }
}

#[tokio::test]
async fn a_dead_refresh_token_is_no_missing_permission() {
    let platform = Platform::start().await;
    let answer = serde_json::json!({
        "error": "invalid_grant",
        "error_description": "AADSTS700082: The refresh token has expired due to inactivity.",
        "error_codes": [700_082],
    });
    platform
        .answer(json_response(400, answer.to_string()))
        .await;
    let store = MemoryStore::default();
    let error = session(&platform, &store).imap_token().await.unwrap_err();
    assert!(!error.needs_permission());
    assert_eq!(error.kind(), AuthErrorKind::SignInAgain);
}
