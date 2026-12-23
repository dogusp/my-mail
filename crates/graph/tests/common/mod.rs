//! Shared pieces of the integration tests: a fake Microsoft Graph (`wiremock`) answering with
//! Graph's response shapes (synthetic values only, `tests/fixtures/`: `example.com` addresses,
//! ids marked `FAKE`), and a token source that counts what it is asked.

#![allow(dead_code, reason = "each test file uses a different part")]

use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use my_mail_auth::AccessToken;
use my_mail_graph::{
    AccessTokens, GraphClient, GraphConfig, GraphEndpoint, RetryPolicy, TokenProblem,
    TokenUnavailable,
};
use url::Url;
use wiremock::{MockServer, Request, ResponseTemplate};

/// A fixture from `tests/fixtures/`, with `{{base}}` replaced by the fake Graph's address.
pub(crate) fn fixture(name: &str, server: &MockServer) -> String {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{path}: {error}"))
        .replace("{{base}}", &base(server))
}

/// The fake Graph's base address: `http://127.0.0.1:<port>/v1.0`.
pub(crate) fn base(server: &MockServer) -> String {
    format!("{}/v1.0", server.uri())
}

/// A JSON answer with a fixture.
pub(crate) fn json(status: u16, body: String) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(body, "application/json")
}

/// A token source: hands out `token-1`, then `token-2` after the first is rejected, and so on.
/// It can be made to fail.
#[derive(Default)]
pub(crate) struct FakeTokens {
    pub(crate) generation: Mutex<u32>,
    pub(crate) asked: Mutex<u32>,
    pub(crate) rejected: Mutex<Vec<String>>,
    pub(crate) fail: Mutex<Option<TokenProblem>>,
    /// Fails from this request for a token on (1 is the first).
    pub(crate) fail_from: Mutex<Option<(u32, TokenProblem)>>,
}

impl FakeTokens {
    pub(crate) fn failing(problem: TokenProblem) -> Self {
        let tokens = Self::default();
        *tokens.fail.lock().unwrap() = Some(problem);
        tokens
    }

    /// Hands out the first `good` tokens, then fails with `problem`.
    pub(crate) fn failing_after(good: u32, problem: TokenProblem) -> Self {
        let tokens = Self::default();
        *tokens.fail_from.lock().unwrap() = Some((good + 1, problem));
        tokens
    }

    pub(crate) fn asked(&self) -> u32 {
        *self.asked.lock().unwrap()
    }

    pub(crate) fn rejected(&self) -> Vec<String> {
        self.rejected.lock().unwrap().clone()
    }
}

impl AccessTokens for FakeTokens {
    fn access_token(
        &self,
    ) -> impl std::future::Future<Output = Result<AccessToken, TokenUnavailable>> + Send {
        let asked = {
            let mut asked = self.asked.lock().unwrap();
            *asked += 1;
            *asked
        };
        let later = (*self.fail_from.lock().unwrap())
            .and_then(|(from, problem)| (asked >= from).then_some(problem));
        let failure = (*self.fail.lock().unwrap()).or(later);
        let answer = if let Some(problem) = failure {
            Err(TokenUnavailable::bare(problem))
        } else {
            let generation = *self.generation.lock().unwrap() + 1;
            Ok(AccessToken::new(
                format!("token-{generation}"),
                SystemTime::now() + Duration::from_secs(3600),
            ))
        };
        std::future::ready(answer)
    }

    fn reject(&self, refused: &AccessToken) -> impl std::future::Future<Output = ()> + Send {
        self.rejected
            .lock()
            .unwrap()
            .push(refused.expose_secret().to_owned());
        let mut generation = self.generation.lock().unwrap();
        if refused.expose_secret() == format!("token-{}", *generation + 1) {
            *generation += 1;
        }
        std::future::ready(())
    }
}

/// Retries quick enough for tests: three retries from 10 ms, waits of at most 2 s.
pub(crate) fn quick_retry() -> RetryPolicy {
    RetryPolicy::new(3, Duration::from_millis(10), Duration::from_secs(2))
}

/// The configuration for the fake Graph.
pub(crate) fn config(server: &MockServer) -> GraphConfig {
    GraphConfig::default()
        .with_endpoint(GraphEndpoint::at(Url::parse(&base(server)).unwrap()).unwrap())
        .with_retry(quick_retry())
        .with_timeouts(Duration::from_secs(5), Duration::from_secs(10))
}

/// A client of the fake Graph with its own token source.
pub(crate) fn client(server: &MockServer) -> GraphClient<std::sync::Arc<FakeTokens>> {
    client_with(server, std::sync::Arc::new(FakeTokens::default()))
}

pub(crate) fn client_with(
    server: &MockServer,
    tokens: std::sync::Arc<FakeTokens>,
) -> GraphClient<std::sync::Arc<FakeTokens>> {
    GraphClient::new(config(server), tokens).unwrap()
}

/// The values of a header, in order.
pub(crate) fn header_values(request: &Request, name: &str) -> Vec<String> {
    request
        .headers
        .get_all(name)
        .iter()
        .map(|value| value.to_str().unwrap().to_owned())
        .collect()
}

/// The `Prefer` preferences of a request, whether sent as several headers or one.
pub(crate) fn preferences(request: &Request) -> Vec<String> {
    header_values(request, "prefer")
        .iter()
        .flat_map(|value| value.split(',').map(|part| part.trim().to_owned()))
        .collect()
}

/// The query parameters of a request, decoded.
pub(crate) fn query(request: &Request) -> Vec<(String, String)> {
    request
        .url
        .query_pairs()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect()
}

/// What `work` comes to, which must not take for ever: a circle of links that is not noticed has no end.
pub(crate) async fn in_time<F: Future>(work: F) -> F::Output {
    tokio::time::timeout(std::time::Duration::from_secs(30), work)
        .await
        .expect("it never ends")
}
