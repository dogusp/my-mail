//! A whole sign-in against a fake identity platform: the authorisation URL, the loopback listener
//! with a simulated browser following Microsoft's redirect (and other programs poking at it), the
//! code redeemed with PKCE, and every way it can fail.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::net::{Ipv6Addr, SocketAddr, TcpListener as StdListener};
use std::time::{Duration, Instant, SystemTime};

use common::{
    CLIENT, OBJECT, Platform, TENANT, client_id, fixture, id_token, id_token_with, json_response,
    query, redirect, registration, s256,
};
use my_mail_auth::{
    AuthConfig, AuthError, AuthErrorKind, Authenticator, IMAP_PERMISSION, IdentityPlatform,
    OUR_CLIENT_ID, PendingSignIn, SignInRegistration, SignInRequest, Tenant,
};
use my_mail_model::{AccountKind, AppRegistration};
use serde_json::json;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use url::Url;
use wiremock::{Mock, ResponseTemplate, matchers};

async fn start(platform: &Platform) -> PendingSignIn {
    platform
        .authenticator()
        .start_sign_in(SignInRequest::new(registration()))
        .await
        .unwrap()
}

fn state_of(pending: &PendingSignIn) -> String {
    query(pending.authorization_url())["state"].clone()
}

fn port_of(pending: &PendingSignIn) -> u16 {
    Url::parse(pending.redirect_uri()).unwrap().port().unwrap()
}

/// Raw bytes to the listener; returns what came back (possibly nothing).
async fn raw(port: u16, bytes: &[u8]) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let _ = stream.write_all(bytes).await;
    let mut answer = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut answer)).await;
    String::from_utf8_lossy(&answer).into_owned()
}

#[tokio::test]
#[allow(
    clippy::too_many_lines,
    reason = "one sign-in, followed from the first address to the closed listener"
)]
async fn a_whole_sign_in_through_the_browser() {
    let platform = Platform::start().await;
    platform
        .answer(json_response(
            200,
            fixture("token-code.json", &id_token(OBJECT)),
        ))
        .await;
    let pending = start(&platform).await;

    // The address the browser opens.
    let url = pending.authorization_url().clone();
    assert_eq!(url.path(), format!("/{TENANT}/oauth2/v2.0/authorize"));
    let params = query(&url);
    assert_eq!(params["client_id"], CLIENT);
    assert_eq!(params["response_type"], "code");
    assert_eq!(params["response_mode"], "query");
    assert_eq!(params["code_challenge_method"], "S256");
    assert_eq!(params["prompt"], "select_account");
    assert_eq!(
        params["scope"],
        "openid profile offline_access User.Read Mail.ReadWrite Mail.Send \
         MailboxSettings.ReadWrite Calendars.ReadWrite"
    );
    assert_eq!(params["redirect_uri"], pending.redirect_uri());
    assert!(pending.redirect_uri().starts_with("http://localhost:"));
    assert_eq!(params["state"].len(), 43);
    assert!(format!("{pending:?}").starts_with("PendingSignIn"));

    let redirect_uri = pending.redirect_uri().to_owned();
    let state = state_of(&pending);
    let challenge = params["code_challenge"].clone();
    let finish = tokio::spawn(pending.finish());

    // The browser asks for a favicon first, and something else probes the port: both ignored.
    let favicon = common::browser(&format!("{redirect_uri}/favicon.ico"))
        .send()
        .await
        .unwrap();
    assert_eq!(favicon.status(), 404);
    let wrong = redirect(&redirect_uri, "code=stolen&state=guessed").await;
    assert_eq!(wrong.status, 400);
    assert!(!finish.is_finished());

    // Microsoft sends the browser back.
    let page = redirect(
        &redirect_uri,
        &format!("code=FAKE-AUTH-CODE&state={state}&session_state=x"),
    )
    .await;
    assert_eq!(page.status, 200);
    assert!(page.body.contains("Signed in"), "{}", page.body);
    assert_eq!(page.headers["content-type"], "text/html; charset=utf-8");
    assert_eq!(page.headers["referrer-policy"], "no-referrer");
    assert!(
        page.headers["content-security-policy"]
            .to_str()
            .unwrap()
            .starts_with("default-src 'none'")
    );

    let signed_in = finish.await.unwrap().unwrap();
    assert_eq!(signed_in.account.id.tenant_id.to_string(), TENANT);
    assert_eq!(signed_in.account.id.object_id.to_string(), OBJECT);
    assert_eq!(signed_in.account.kind(), AccountKind::WorkOrSchool);
    assert_eq!(
        signed_in.account.username.as_deref(),
        Some("person@example.com")
    );
    assert_eq!(
        signed_in.account.display_name.as_deref(),
        Some("Test Person")
    );
    assert_eq!(signed_in.registration, registration());
    assert_eq!(
        signed_in.app_registration(),
        AppRegistration::Organisation {
            client_id: client_id(),
            tenant_id: TENANT.parse().unwrap(),
        }
    );
    assert_eq!(
        signed_in.tokens.access.expose_secret(),
        "FAKE-ACCESS-TOKEN-1"
    );
    assert_eq!(
        signed_in.tokens.refresh.expose_secret(),
        "FAKE-REFRESH-TOKEN-1"
    );
    assert!(
        signed_in
            .tokens
            .granted_scopes
            .contains(&"https://graph.microsoft.com/Mail.Send".to_owned())
    );
    let lifetime = signed_in
        .tokens
        .access
        .expires_at()
        .duration_since(SystemTime::now())
        .unwrap();
    assert!(
        lifetime > Duration::from_secs(4700) && lifetime <= Duration::from_secs(4766),
        "{lifetime:?}"
    );
    let shown = format!("{signed_in:?}");
    for private in [
        "FAKE-ACCESS",
        "FAKE-REFRESH",
        "person@example.com",
        "Test Person",
    ] {
        assert!(!shown.contains(private), "{private} in {shown}");
    }
    assert!(shown.contains(OBJECT), "{shown}");

    // The code was redeemed once, with the verifier behind the challenge.
    let requests = platform.token_requests().await;
    assert_eq!(requests.len(), 1);
    let form = &requests[0];
    assert_eq!(form["grant_type"], "authorization_code");
    assert_eq!(form["client_id"], CLIENT);
    assert_eq!(form["code"], "FAKE-AUTH-CODE");
    assert_eq!(form["redirect_uri"], redirect_uri);
    assert_eq!(s256(&form["code_verifier"]), challenge);
    assert_eq!(form["scope"], query(&url)["scope"]);
    assert!(
        !form.contains_key("client_secret"),
        "a public client has no secret"
    );
    assert_eq!(form.len(), 6);

    // The listener is gone.
    assert!(
        TcpStream::connect(("127.0.0.1", port_of_uri(&redirect_uri)))
            .await
            .is_err()
    );
}

fn port_of_uri(uri: &str) -> u16 {
    Url::parse(uri).unwrap().port().unwrap()
}

#[tokio::test]
async fn every_sign_in_has_its_own_port_state_and_challenge() {
    let platform = Platform::start().await;
    let a = start(&platform).await;
    let b = start(&platform).await;
    assert_ne!(port_of(&a), port_of(&b));
    assert_ne!(state_of(&a), state_of(&b));
    assert_ne!(
        query(a.authorization_url())["code_challenge"],
        query(b.authorization_url())["code_challenge"]
    );
}

#[tokio::test]
async fn a_login_hint_goes_straight_to_the_account() {
    let platform = Platform::start().await;
    let pending = platform
        .authenticator()
        .start_sign_in(SignInRequest::new(registration()).with_login_hint("person@example.com"))
        .await
        .unwrap();
    let params = query(pending.authorization_url());
    assert_eq!(params["login_hint"], "person@example.com");
    assert!(!params.contains_key("prompt"));
}

#[tokio::test]
async fn our_registration_signs_in_everyone_through_common() {
    let authenticator = Authenticator::new(&AuthConfig::default()).unwrap();
    let pending = authenticator
        .start_sign_in(SignInRequest::new(SignInRegistration::ours()))
        .await
        .unwrap();
    let url = pending.authorization_url();
    assert_eq!(url.host_str(), Some("login.microsoftonline.com"));
    assert_eq!(url.scheme(), "https");
    assert_eq!(url.path(), "/common/oauth2/v2.0/authorize");
    assert_eq!(query(url)["client_id"], OUR_CLIENT_ID.to_string());
}

#[tokio::test]
async fn the_answer_reaches_the_listener_over_ipv6_too() {
    // Only where this computer has an IPv6 loopback.
    if StdListener::bind(SocketAddr::from((Ipv6Addr::LOCALHOST, 0))).is_err() {
        eprintln!("no IPv6 loopback here; skipped");
        return;
    }
    let platform = Platform::start().await;
    platform
        .answer(json_response(
            200,
            fixture("token-code.json", &id_token(OBJECT)),
        ))
        .await;
    let pending = start(&platform).await;
    let port = port_of(&pending);
    let state = state_of(&pending);
    let finish = tokio::spawn(pending.finish());
    let page = redirect(
        &format!("http://[::1]:{port}"),
        &format!("code=c&state={state}"),
    )
    .await;
    assert_eq!(page.status, 200);
    assert!(finish.await.unwrap().is_ok());
}

#[tokio::test]
async fn hostile_and_broken_requests_do_not_stop_the_listener() {
    let platform = Platform::start().await;
    platform
        .answer(json_response(
            200,
            fixture("token-code.json", &id_token(OBJECT)),
        ))
        .await;
    let pending = start(&platform).await;
    let port = port_of(&pending);
    let state = state_of(&pending);
    let redirect_uri = pending.redirect_uri().to_owned();
    let finish = tokio::spawn(pending.finish());

    // A connection that never says anything, held open while the real answer arrives.
    let _idle = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    // Garbage instead of HTTP.
    let garbage = raw(
        port,
        b"\x16\x03\x01\x02\x00\x01\x00\x01\xfc\x03\x03 not http\r\n\r\n",
    )
    .await;
    assert!(
        garbage.is_empty() || garbage.starts_with("HTTP/1.1 400"),
        "{garbage}"
    );
    // A request far larger than any answer.
    let huge = format!(
        "GET /?code={}&state={state} HTTP/1.1\r\nHost: localhost\r\n\r\n",
        "a".repeat(64 * 1024)
    );
    let answer = raw(port, huge.as_bytes()).await;
    assert!(
        answer.is_empty()
            || answer.starts_with("HTTP/1.1 431")
            || answer.starts_with("HTTP/1.1 400"),
        "{answer:.60}"
    );
    // A POST with the right state, repeated parameters, an empty code, a wrong state.
    let refused = raw(
        port,
        format!(
            "POST /?code=x&state={state} HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\n\r\n"
        )
        .as_bytes(),
    )
    .await;
    assert!(refused.starts_with("HTTP/1.1 405"), "{refused:.60}");
    for bad in [
        format!("code=x&code=y&state={state}"),
        format!("code=&state={state}"),
        format!("code=x&error=access_denied&state={state}"),
        format!("code=x&state={state}&state={state}"),
        "code=x&state=".to_owned(),
        format!("code=x&state={}", &state[1..]),
    ] {
        assert_eq!(redirect(&redirect_uri, &bad).await.status, 400, "{bad}");
    }
    assert!(!finish.is_finished(), "nothing above is the answer");

    let page = redirect(&redirect_uri, &format!("code=real&state={state}")).await;
    assert_eq!(page.status, 200);
    finish.await.unwrap().unwrap();
    assert_eq!(platform.token_requests().await[0]["code"], "real");
}

#[tokio::test]
async fn stopping_ends_the_wait_and_closes_the_listener() {
    let platform = Platform::start().await;
    let pending = start(&platform).await;
    let port = port_of(&pending);
    let stopper = pending.stopper();
    let finish = tokio::spawn(pending.finish());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!finish.is_finished(), "it waits as long as needed");
    stopper.stop();
    let error = finish.await.unwrap().unwrap_err();
    assert!(matches!(error, AuthError::Stopped));
    assert_eq!(error.kind(), AuthErrorKind::Stopped);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());
    // Stopping twice, or after the end, does nothing.
    stopper.stop();
    assert_eq!(platform.token_requests().await.len(), 0);
}

#[tokio::test]
async fn stopping_before_waiting_stops_at_once() {
    let platform = Platform::start().await;
    let pending = start(&platform).await;
    pending.stopper().stop();
    assert!(matches!(pending.finish().await, Err(AuthError::Stopped)));
}

#[tokio::test]
async fn dropping_the_sign_in_closes_the_listener() {
    let platform = Platform::start().await;
    let pending = start(&platform).await;
    let port = port_of(&pending);
    drop(pending);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());

    let pending = start(&platform).await;
    let port = port_of(&pending);
    let finish = tokio::spawn(pending.finish());
    tokio::time::sleep(Duration::from_millis(50)).await;
    finish.abort();
    let _ = finish.await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());
}

#[tokio::test]
async fn stopping_while_the_code_is_redeemed_stops_too() {
    let platform = Platform::start().await;
    platform
        .answer(
            json_response(200, fixture("token-code.json", &id_token(OBJECT)))
                .set_delay(Duration::from_secs(5)),
        )
        .await;
    let pending = start(&platform).await;
    let stopper = pending.stopper();
    let redirect_uri = pending.redirect_uri().to_owned();
    let state = state_of(&pending);
    let finish = tokio::spawn(pending.finish());
    redirect(&redirect_uri, &format!("code=c&state={state}")).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let started = Instant::now();
    stopper.stop();
    assert!(matches!(finish.await.unwrap(), Err(AuthError::Stopped)));
    assert!(started.elapsed() < Duration::from_secs(2));
}

/// The browser comes back with an error; the sign-in ends with this kind.
async fn browser_error(query_string: &str) -> AuthError {
    let platform = Platform::start().await;
    let pending = start(&platform).await;
    let redirect_uri = pending.redirect_uri().to_owned();
    let state = state_of(&pending);
    let finish = tokio::spawn(pending.finish());
    let page = redirect(&redirect_uri, &format!("{query_string}&state={state}")).await;
    assert_eq!(page.status, 200);
    assert!(page.body.contains("Sign-in didn't finish"), "{}", page.body);
    let error = finish.await.unwrap().unwrap_err();
    assert!(
        platform.token_requests().await.is_empty(),
        "no code, nothing redeemed"
    );
    error
}

#[tokio::test]
async fn cancelling_on_microsofts_page_is_cancelled() {
    let error = browser_error(
        "error=access_denied&error_subcode=cancel&error_description=AADSTS65004%3a+User+declined+to+consent+to+access+the+app.%0d%0aTrace+ID%3a+0000aaaa-11bb-cccc-dd22-eeeeee333333%0d%0aCorrelation+ID%3a+aaaa0000-bb11-2222-33cc-444444dddddd%0d%0aTimestamp%3a+2026-12-15+09%3a30%3a00Z",
    )
    .await;
    assert_eq!(error.kind(), AuthErrorKind::Cancelled);
    let details = error.server_error().unwrap();
    assert_eq!(details.code(), Some(65004));
    assert_eq!(details.suberror(), Some("cancel"));
    assert_eq!(
        details.trace_id(),
        Some("0000aaaa-11bb-cccc-dd22-eeeeee333333")
    );
    // The documented example: access_denied without a code.
    let error =
        browser_error("error=access_denied&error_description=the+user+canceled+the+authentication")
            .await;
    assert_eq!(error.kind(), AuthErrorKind::Cancelled);
}

#[tokio::test]
async fn an_organisation_that_must_approve_the_app_is_told_apart() {
    for code in [65001, 90094, 90095] {
        let error = browser_error(&format!(
            "error=access_denied&error_description=AADSTS{code}%3a+Admin+approval+needed."
        ))
        .await;
        assert_eq!(error.kind(), AuthErrorKind::AdminConsentRequired, "{code}");
        let AuthError::AdminConsentRequired { client_id: id, .. } = error else {
            panic!("admin consent")
        };
        assert_eq!(id, client_id(), "the message for the IT team names the app");
    }
}

#[tokio::test]
async fn conditional_access_is_told_apart_with_its_code() {
    for code in [53003, 53000, 530_003, 50105] {
        let error = browser_error(&format!(
            "error=access_denied&error_description=AADSTS{code}%3a+Blocked."
        ))
        .await;
        assert_eq!(error.kind(), AuthErrorKind::BlockedByPolicy, "{code}");
        assert_eq!(error.code(), Some(code));
    }
}

#[tokio::test]
async fn other_browser_errors_keep_their_details() {
    let error = browser_error(
        "error=invalid_request&error_description=AADSTS50011%3a+The+redirect+URI+does+not+match.",
    )
    .await;
    assert!(matches!(
        error,
        AuthError::RegistrationMisconfigured { code: 50011, .. }
    ));
    assert_eq!(error.kind(), AuthErrorKind::Other);
    assert!(
        error
            .technical_details()
            .contains("AADSTS50011: The redirect URI does not match.")
    );

    let error = browser_error("error=server_error").await;
    assert!(matches!(error, AuthError::Server(_)));
    assert_eq!(error.server_error().unwrap().error(), "server_error");
}

/// The browser brings a code, the token endpoint answers with this.
async fn redeem(
    response: ResponseTemplate,
) -> (Result<my_mail_auth::SignedIn, AuthError>, Platform) {
    let platform = Platform::start().await;
    platform.answer(response).await;
    let pending = start(&platform).await;
    let redirect_uri = pending.redirect_uri().to_owned();
    let state = state_of(&pending);
    let finish = tokio::spawn(pending.finish());
    redirect(&redirect_uri, &format!("code=c&state={state}")).await;
    (finish.await.unwrap(), platform)
}

#[tokio::test]
async fn redeeming_errors_are_classified() {
    type Check = fn(&AuthError) -> bool;
    let cases: [(&str, u16, Check); 5] = [
        (
            "error-54005.json",
            400,
            |e| matches!(e, AuthError::Server(d) if d.code() == Some(54005)),
        ),
        ("error-50011.json", 400, |e| {
            matches!(e, AuthError::RegistrationMisconfigured { code: 50011, .. })
        }),
        ("error-7000218.json", 401, |e| {
            matches!(
                e,
                AuthError::RegistrationMisconfigured {
                    code: 7_000_218,
                    ..
                }
            )
        }),
        ("error-65001.json", 400, |e| {
            matches!(e, AuthError::AdminConsentRequired { .. })
        }),
        ("error-53003.json", 400, |e| {
            matches!(e, AuthError::BlockedByPolicy { code: 53003, .. })
        }),
    ];
    for (name, status, expected) in cases {
        let (result, _) = redeem(json_response(status, fixture(name, ""))).await;
        let error = result.unwrap_err();
        assert!(expected(&error), "{name}: {error:?}");
        let details = error.server_error().unwrap();
        assert_eq!(details.http_status(), Some(status));
        assert_eq!(
            details.trace_id(),
            Some("0000aaaa-11bb-cccc-dd22-eeeeee333333")
        );
        assert_eq!(
            details.correlation_id(),
            Some("aaaa0000-bb11-2222-33cc-444444dddddd")
        );
        assert_eq!(details.timestamp(), Some("2026-12-15 09:30:00Z"));
    }
}

#[tokio::test]
async fn an_answer_without_what_a_sign_in_needs_is_refused() {
    let no_id_token =
        r#"{"token_type":"Bearer","expires_in":3599,"access_token":"a","refresh_token":"r"}"#;
    let (result, _) = redeem(json_response(200, no_id_token.to_owned())).await;
    assert!(matches!(
        result,
        Err(AuthError::InvalidIdToken("the answer has no ID token"))
    ));

    let no_refresh = format!(
        r#"{{"token_type":"Bearer","expires_in":3599,"access_token":"a","id_token":"{}"}}"#,
        id_token(OBJECT)
    );
    let (result, _) = redeem(json_response(200, no_refresh)).await;
    assert!(matches!(
        result,
        Err(AuthError::UnexpectedResponse {
            status: 200,
            problem: "the answer has no refresh token"
        })
    ));

    let other_app = id_token_with(
        &json!({"aud": "99999999-aaaa-2222-bbbb-3333cccc4444", "tid": TENANT, "oid": OBJECT}),
    );
    let (result, _) = redeem(json_response(200, fixture("token-code.json", &other_app))).await;
    assert!(matches!(
        result,
        Err(AuthError::InvalidIdToken("it was issued to another app"))
    ));

    let other_tenant = id_token_with(
        &json!({"aud": CLIENT, "tid": "99999999-0000-cccc-1111-dddd2222eeee", "oid": OBJECT}),
    );
    let (result, _) = redeem(json_response(
        200,
        fixture("token-code.json", &other_tenant),
    ))
    .await;
    assert!(matches!(
        result,
        Err(AuthError::InvalidIdToken(
            "it is for another tenant than the one asked"
        ))
    ));
}

#[tokio::test]
async fn a_busy_token_endpoint_is_retried_after_it_says() {
    let platform = Platform::start().await;
    platform
        .answer_times(
            1,
            json_response(429, fixture("error-503.json", "")).insert_header("retry-after", "1"),
        )
        .await;
    platform
        .answer(json_response(
            200,
            fixture("token-code.json", &id_token(OBJECT)),
        ))
        .await;
    let pending = start(&platform).await;
    let redirect_uri = pending.redirect_uri().to_owned();
    let state = state_of(&pending);
    let finish = tokio::spawn(pending.finish());
    let started = Instant::now();
    redirect(&redirect_uri, &format!("code=c&state={state}")).await;
    finish.await.unwrap().unwrap();
    assert!(
        started.elapsed() >= Duration::from_secs(1),
        "Retry-After was obeyed"
    );
    let requests = platform.token_requests().await;
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0], requests[1], "the same request again");
}

#[tokio::test]
async fn a_plain_http_platform_is_refused_off_the_loopback() {
    assert!(matches!(
        IdentityPlatform::at(Url::parse("http://login.example").unwrap()),
        Err(AuthError::InvalidEndpoint(_))
    ));
}

#[tokio::test]
async fn a_domain_tenant_is_pinned_to_the_directory_it_signed_in_to() {
    let platform = Platform::start().await;
    let domain = "contoso.onmicrosoft.com".parse::<Tenant>().unwrap();
    let pending = platform
        .authenticator()
        .start_sign_in(SignInRequest::new(SignInRegistration::organisation(
            client_id(),
            domain,
        )))
        .await
        .unwrap();
    // The endpoints are built with the domain the user typed.
    assert_eq!(
        pending.authorization_url().path(),
        "/contoso.onmicrosoft.com/oauth2/v2.0/authorize"
    );
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/contoso.onmicrosoft.com/oauth2/v2.0/token"))
        .respond_with(json_response(
            200,
            fixture("token-code.json", &id_token(OBJECT)),
        ))
        .mount(&platform.server)
        .await;
    let redirect_uri = pending.redirect_uri().to_owned();
    let state = state_of(&pending);
    let finish = tokio::spawn(pending.finish());
    redirect(&redirect_uri, &format!("code=c&state={state}")).await;
    let signed_in = finish.await.unwrap().unwrap();
    // What is kept is the directory from the token, not the domain.
    assert_eq!(signed_in.registration, registration());
    assert_eq!(
        signed_in.app_registration(),
        AppRegistration::Organisation {
            client_id: client_id(),
            tenant_id: TENANT.parse().unwrap(),
        }
    );
}

#[tokio::test]
async fn our_registration_stays_ours_after_a_sign_in() {
    let platform = Platform::start().await;
    let ours = SignInRegistration::ours();
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/common/oauth2/v2.0/token"))
        .respond_with(json_response(
            200,
            fixture(
                "token-code.json",
                &id_token_with(&json!({
                    "aud": OUR_CLIENT_ID.to_string(),
                    "tid": TENANT,
                    "oid": OBJECT,
                })),
            ),
        ))
        .mount(&platform.server)
        .await;
    let pending = platform
        .authenticator()
        .start_sign_in(SignInRequest::new(ours.clone()))
        .await
        .unwrap();
    let redirect_uri = pending.redirect_uri().to_owned();
    let state = state_of(&pending);
    let finish = tokio::spawn(pending.finish());
    redirect(&redirect_uri, &format!("code=c&state={state}")).await;
    let signed_in = finish.await.unwrap().unwrap();
    assert_eq!(signed_in.registration, ours);
    assert_eq!(signed_in.app_registration(), AppRegistration::MyMail);
    assert_eq!(signed_in.account.username, None);
    assert!(format!("{signed_in:?}").contains("username: None"));
}

#[test]
fn a_sign_in_request_does_not_show_its_login_hint() {
    let request = SignInRequest::new(registration()).with_login_hint("person@example.com");
    let shown = format!("{request:?}");
    assert!(!shown.contains("person@example.com"), "{shown}");
    assert!(shown.contains("login_hint: Some([redacted])"), "{shown}");
    let shown = format!("{:?}", SignInRequest::new(registration()));
    assert!(shown.contains("login_hint: None"), "{shown}");
}

#[tokio::test]
async fn a_further_permission_is_asked_for_beside_the_others() {
    let platform = Platform::start().await;
    // Without a list, what was asked for is granted.
    let mut answer: serde_json::Value =
        serde_json::from_str(&fixture("token-code.json", &id_token(OBJECT))).unwrap();
    answer.as_object_mut().unwrap().remove("scope");
    platform
        .answer(json_response(200, answer.to_string()))
        .await;
    let request = SignInRequest::new(registration())
        .with_login_hint("person@example.com")
        .with_further(["Contacts.ReadWrite"]);
    let pending = platform
        .authenticator()
        .start_sign_in(request)
        .await
        .unwrap();
    let scope = query(pending.authorization_url())["scope"].clone();
    assert_eq!(
        scope,
        format!("{} Contacts.ReadWrite", my_mail_auth::SCOPES.join(" "))
    );
    let (uri, state) = (pending.redirect_uri().to_owned(), state_of(&pending));
    let waiting = tokio::spawn(pending.finish());
    redirect(&uri, &format!("code=FAKE-AUTH-CODE&state={state}")).await;
    let signed_in = waiting.await.unwrap().unwrap();
    assert_eq!(platform.token_requests().await[0]["scope"], scope);
    assert_eq!(signed_in.tokens.granted_scopes.join(" "), scope);
}

/// The page asks for both at once, the code is for Graph alone, and a second token shows that the mail server was allowed too.
#[tokio::test]
async fn the_mail_server_is_asked_for_on_the_same_page() {
    let consent = serde_json::json!({
        "error": "invalid_grant",
        "error_description": "AADSTS65001: The user or administrator has not consented to use the application.",
        "error_codes": [65001],
        "suberror": "consent_required",
    });
    for is_allowed in [true, false] {
        let platform = Platform::start().await;
        let code = fixture("token-code.json", &id_token(OBJECT));
        platform.answer_times(1, json_response(200, code)).await;
        let answer = if is_allowed {
            let answer = serde_json::json!({
                "token_type": "Bearer",
                "scope": IMAP_PERMISSION,
                "expires_in": 3599,
                "access_token": "FAKE-IMAP-TOKEN",
                "refresh_token": "FAKE-REFRESH-TOKEN-OF-IMAP",
            });
            json_response(200, answer.to_string())
        } else {
            json_response(400, consent.to_string())
        };
        platform.answer(answer).await;
        let request = SignInRequest::new(registration())
            .with_further(["Contacts.ReadWrite", IMAP_PERMISSION]);
        let pending = platform
            .authenticator()
            .start_sign_in(request)
            .await
            .unwrap();
        let graphs = format!("{} Contacts.ReadWrite", my_mail_auth::SCOPES.join(" "));
        assert_eq!(
            query(pending.authorization_url())["scope"],
            format!("{graphs} {IMAP_PERMISSION}")
        );
        let (uri, state) = (pending.redirect_uri().to_owned(), state_of(&pending));
        let waiting = tokio::spawn(pending.finish());
        redirect(&uri, &format!("code=FAKE-AUTH-CODE&state={state}")).await;
        let ended = waiting.await.unwrap();
        let asked = platform.token_requests().await;
        assert_eq!(asked[0]["scope"], graphs);
        assert_eq!(asked[1]["grant_type"], "refresh_token");
        assert_eq!(
            asked[1]["scope"],
            format!("{IMAP_PERMISSION} offline_access")
        );
        if is_allowed {
            let tokens = ended.unwrap().tokens;
            assert_eq!(tokens.refresh.expose_secret(), "FAKE-REFRESH-TOKEN-OF-IMAP");
            assert!(
                tokens
                    .granted_scopes
                    .iter()
                    .any(|one| one == IMAP_PERMISSION)
            );
            assert_ne!(tokens.access.expose_secret(), "FAKE-IMAP-TOKEN");
        } else {
            let error = ended.unwrap_err();
            assert!(error.needs_permission());
            assert_eq!(error.kind(), AuthErrorKind::AdminConsentRequired);
        }
    }
}
