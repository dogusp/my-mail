//! Shared pieces of the integration tests: a fake identity platform (`wiremock`) answering with
//! Microsoft's response shapes (fake values only, `tests/fixtures/`), ID tokens, and a simulated
//! browser that follows the redirect.

#![allow(dead_code, reason = "each test file uses a different part")]

use std::collections::HashMap;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use my_mail_auth::{
    AuthConfig, Authenticator, IdentityPlatform, RetryPolicy, SignInRegistration, Tenant,
};
use my_mail_model::{ClientId, IdentityKey};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use url::Url;
use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers};

pub(crate) const CLIENT: &str = "00001111-aaaa-2222-bbbb-3333cccc4444";
pub(crate) const TENANT: &str = "aaaabbbb-0000-cccc-1111-dddd2222eeee";
pub(crate) const OBJECT: &str = "11112222-bbbb-3333-cccc-4444dddd5555";
pub(crate) const OTHER_OBJECT: &str = "99998888-bbbb-3333-cccc-4444dddd5555";

pub(crate) fn client_id() -> ClientId {
    CLIENT.parse().unwrap()
}

/// An organisation's own registration in the fake tenant.
pub(crate) fn registration() -> SignInRegistration {
    SignInRegistration::organisation(client_id(), Tenant::Id(TENANT.parse().unwrap()))
}

/// The fake account's identity.
pub(crate) fn identity_key(object: &str) -> IdentityKey {
    IdentityKey {
        tenant_id: TENANT.parse().unwrap(),
        object_id: object.parse().unwrap(),
    }
}

/// A fixture from `tests/fixtures/`, with `{{ID_TOKEN}}` replaced.
pub(crate) fn fixture(name: &str, id_token: &str) -> String {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{path}: {error}"))
        .replace("{{ID_TOKEN}}", id_token)
}

/// An unsigned ID token (the signature part is a placeholder) with Microsoft's v2 claims.
pub(crate) fn id_token(object: &str) -> String {
    id_token_with(&json!({
        "ver": "2.0",
        "iss": format!("https://login.microsoftonline.com/{TENANT}/v2.0"),
        "sub": "fake-pairwise-subject",
        "aud": CLIENT,
        "exp": 4_000_000_000_u64,
        "iat": 1_765_000_000_u64,
        "nbf": 1_765_000_000_u64,
        "name": "Test Person",
        "preferred_username": "person@example.com",
        "oid": object,
        "tid": TENANT,
        "aio": "fake",
        "uti": "fake",
    }))
}

pub(crate) fn id_token_with(claims: &Value) -> String {
    let header = URL_SAFE_NO_PAD.encode(br#"{"typ":"JWT","alg":"RS256","kid":"fake-key"}"#);
    format!(
        "{header}.{}.ZmFrZS1zaWduYXR1cmU",
        URL_SAFE_NO_PAD.encode(claims.to_string())
    )
}

/// A JSON answer with Microsoft's content type.
pub(crate) fn json_response(status: u16, body: String) -> ResponseTemplate {
    ResponseTemplate::new(status)
        .insert_header("content-type", "application/json; charset=utf-8")
        .insert_header("cache-control", "no-store, no-cache")
        .set_body_string(body)
}

/// A fake identity platform.
pub(crate) struct Platform {
    pub(crate) server: MockServer,
}

impl Platform {
    pub(crate) async fn start() -> Self {
        Self {
            server: MockServer::start().await,
        }
    }

    pub(crate) fn platform(&self) -> IdentityPlatform {
        IdentityPlatform::at(Url::parse(&self.server.uri()).unwrap()).unwrap()
    }

    /// An authenticator for it that retries fast.
    pub(crate) fn authenticator(&self) -> Authenticator {
        Authenticator::new(&self.config()).unwrap()
    }

    pub(crate) fn config(&self) -> AuthConfig {
        AuthConfig::default()
            .with_platform(self.platform())
            .with_timeouts(Duration::from_secs(5), Duration::from_secs(10))
            .with_retry(RetryPolicy::new(
                2,
                Duration::from_millis(10),
                Duration::from_secs(5),
            ))
    }

    pub(crate) fn token_path() -> String {
        format!("/{TENANT}/oauth2/v2.0/token")
    }

    /// Answers every token request with this.
    pub(crate) async fn answer(&self, response: ResponseTemplate) {
        Mock::given(matchers::method("POST"))
            .and(matchers::path(Self::token_path()))
            .respond_with(response)
            .mount(&self.server)
            .await;
    }

    /// Answers every token request with what `respond` makes of it.
    pub(crate) async fn answer_with(
        &self,
        respond: impl Fn(&Request) -> ResponseTemplate + Send + Sync + 'static,
    ) {
        Mock::given(matchers::method("POST"))
            .and(matchers::path(Self::token_path()))
            .respond_with(respond)
            .mount(&self.server)
            .await;
    }

    /// Answers the first `times` token requests with this.
    pub(crate) async fn answer_times(&self, times: u64, response: ResponseTemplate) {
        Mock::given(matchers::method("POST"))
            .and(matchers::path(Self::token_path()))
            .respond_with(response)
            .up_to_n_times(times)
            .with_priority(1)
            .mount(&self.server)
            .await;
    }

    /// The token requests received, as form fields.
    pub(crate) async fn token_requests(&self) -> Vec<HashMap<String, String>> {
        self.server
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .filter(|request| request.url.path() == Self::token_path())
            .map(form)
            .collect()
    }
}

/// A request's form body.
pub(crate) fn form(request: &Request) -> HashMap<String, String> {
    assert_eq!(
        request
            .headers
            .get("content-type")
            .map(|value| value.to_str().unwrap()),
        Some("application/x-www-form-urlencoded"),
    );
    url::form_urlencoded::parse(&request.body)
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect()
}

/// The query of a URL as a map; a repeated key fails the test.
pub(crate) fn query(url: &Url) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for (key, value) in url.query_pairs() {
        assert!(
            map.insert(key.to_string(), value.to_string()).is_none(),
            "{key} twice"
        );
    }
    map
}

/// `BASE64URL(SHA256(verifier))`, computed independently of the crate.
pub(crate) fn s256(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// A browser that opens `url` on this computer: plain HTTP, no proxy, no redirects.
pub(crate) fn browser(url: &str) -> reqwest::RequestBuilder {
    let url: url::Url = url.parse().unwrap();
    my_mail_auth::guard::local_only(&url);
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap()
        .get(url)
}

/// What the browser saw after it followed the redirect.
pub(crate) struct Page {
    pub(crate) status: u16,
    pub(crate) headers: reqwest::header::HeaderMap,
    pub(crate) body: String,
}

/// The browser follows Microsoft's redirect to `redirect_uri` with this query.
pub(crate) async fn redirect(redirect_uri: &str, query: &str) -> Page {
    let response = browser(&format!("{redirect_uri}/?{query}"))
        .send()
        .await
        .unwrap();
    Page {
        status: response.status().as_u16(),
        headers: response.headers().clone(),
        body: response.text().await.unwrap(),
    }
}
