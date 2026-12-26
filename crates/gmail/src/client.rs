//! The client of one mailbox: requests, the 401 contract, the budget, throttling and batches.

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bytes::Bytes;
use my_mail_auth::AccessToken;
use my_mail_model::Timestamp;
use my_mail_web::{Jitter, RetryPolicy};
use reqwest::header::{ACCEPT, CONTENT_LENGTH, CONTENT_TYPE, HeaderMap, HeaderValue};
use reqwest::{Method, StatusCode};
use serde_json::Value;
use tokio::io::{AsyncWrite, AsyncWriteExt as _};
use tokio::sync::{Semaphore, SemaphorePermit};
use tokio::time::Instant;
use url::Url;

use crate::GmailEndpoint;
use crate::budget::{Budget, Limiter, Priority, QuotaBudget};
use crate::error::{GmailError, Limit, ServiceError};
use crate::large_field::LargeField;
use crate::multipart::{self, BatchAnswer, BatchRequest, MAX_BATCH};
use crate::retry;
use crate::tokens::AccessTokens;

/// The largest ordinary answer read. A message whose body is in the answer is the largest of them:
/// its files are left out (`attachmentId`), its text is not.
const MAX_ANSWER_BYTES: usize = 64 * 1024 * 1024;
/// The largest error answer read; Google's are a few hundred bytes.
const MAX_ERROR_BYTES: usize = 64 * 1024;
/// The longest a download may take in all; one that hangs is ended by
/// [`GmailConfig::request_timeout`], applied to each wait.
const LONGEST_DOWNLOAD: Duration = Duration::from_hours(24);

/// How long a look at a draft is taken to hold: what rests on it (sending it) leaves within this
/// time or not at all. Crates/graph uses the same.
pub const CHECK_HOLDS: Duration = Duration::from_secs(3);

/// How the client reaches Gmail.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct GmailConfig {
    /// Gmail's address.
    pub endpoint: GmailEndpoint,
    /// How long making a connection may take.
    pub connect_timeout: Duration,
    /// How long one request may take, to the end of its answer; of a download, each wait for more
    /// of it.
    pub request_timeout: Duration,
    /// How long one piece of a message (8 MiB) may take to be sent.
    pub upload_timeout: Duration,
    /// How throttling and transient failures are retried.
    pub retry: RetryPolicy,
    /// The quota units the client may use.
    pub budget: QuotaBudget,
    /// How many requests may run at once.
    pub max_concurrent_requests: usize,
    /// How many requests one batch holds: at most 100, and Google advises at most 50.
    pub batch_size: usize,
}

impl Default for GmailConfig {
    /// Google; 15 s to connect, 60 s a request, five minutes for a piece of a message; the default
    /// retries and budget. Google names no number for the requests at once and answers `429` above
    /// it: four, as for Microsoft Graph. Twenty-five messages a batch: half of what Google advises
    /// at most, since a large batch can itself be "too many concurrent requests", and the first
    /// rows of a list come sooner.
    fn default() -> Self {
        Self {
            endpoint: GmailEndpoint::google(),
            connect_timeout: Duration::from_secs(15),
            request_timeout: Duration::from_mins(1),
            upload_timeout: Duration::from_mins(5),
            retry: retry::POLICY,
            budget: QuotaBudget::default(),
            max_concurrent_requests: 4,
            batch_size: 25,
        }
    }
}

impl GmailConfig {
    /// The same configuration for another address.
    #[must_use]
    pub fn with_endpoint(mut self, endpoint: GmailEndpoint) -> Self {
        self.endpoint = endpoint;
        self
    }

    /// The same configuration with other timeouts.
    #[must_use]
    pub fn with_timeouts(mut self, connect: Duration, request: Duration) -> Self {
        self.connect_timeout = connect;
        self.request_timeout = request;
        self
    }

    /// The same configuration with another time limit for a piece of a message.
    #[must_use]
    pub fn with_upload_timeout(mut self, upload: Duration) -> Self {
        self.upload_timeout = upload;
        self
    }

    /// The same configuration with another retry policy.
    #[must_use]
    pub fn with_retry(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    /// The same configuration with another budget.
    #[must_use]
    pub fn with_budget(mut self, budget: QuotaBudget) -> Self {
        self.budget = budget;
        self
    }

    /// The same configuration with another number of requests at once (at least 1).
    #[must_use]
    pub fn with_max_concurrent_requests(mut self, limit: usize) -> Self {
        self.max_concurrent_requests = limit.max(1);
        self
    }

    /// The same configuration with another number of requests in a batch (1 to 100).
    #[must_use]
    pub fn with_batch_size(mut self, size: usize) -> Self {
        self.batch_size = size.clamp(1, MAX_BATCH);
        self
    }
}

/// Whether a request may be sent again when nobody knows what became of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Repeat {
    /// Doing it twice is doing it once: reading, setting labels, the bin.
    Harmless,
    /// Doing it twice may do it twice: sending, creating. Sent again only after `429` and `401`,
    /// which turn a request away before anything is done (google.md, §4.5). In doubt it ends in
    /// [`GmailError::OutcomeUnknown`].
    Never,
}

/// One request to Gmail.
pub(crate) struct Call {
    method: Method,
    pub(crate) url: Url,
    body: Option<(Bytes, HeaderValue)>,
    headers: HeaderMap,
    pub(crate) repeat: Repeat,
    /// Its price in quota units.
    pub(crate) units: u32,
    /// Not sent after this moment.
    latest: Option<Instant>,
    /// As long as its content is large: the time limit is one for each wait, not for the whole
    /// answer.
    download: bool,
    /// Many requests in one.
    batch: bool,
    /// Whoever asks has to look before asking again.
    once: bool,
}

impl Call {
    pub(crate) fn new(method: Method, url: Url, repeat: Repeat, units: u32) -> Self {
        Self {
            method,
            url,
            body: None,
            headers: HeaderMap::new(),
            repeat,
            units,
            latest: None,
            download: false,
            batch: false,
            once: false,
        }
    }

    /// `GET url` whose answer is read as it arrives ([`GmailClient::large_field`]).
    pub(crate) fn download(url: Url, units: u32) -> Self {
        let mut call = Self::get(url, units);
        call.download = true;
        call
    }

    /// `GET url`, at a price of `units`.
    pub(crate) fn get(url: Url, units: u32) -> Self {
        Self::new(Method::GET, url, Repeat::Harmless, units)
    }

    pub(crate) fn post(url: Url, repeat: Repeat, units: u32) -> Self {
        Self::new(Method::POST, url, repeat, units)
    }

    /// `PUT url`: it sets values, so doing it twice changes nothing.
    pub(crate) fn put(url: Url, units: u32) -> Self {
        Self::new(Method::PUT, url, Repeat::Harmless, units)
    }

    /// `PATCH url`, in the same way.
    pub(crate) fn patch(url: Url, units: u32) -> Self {
        Self::new(Method::PATCH, url, Repeat::Harmless, units)
    }

    /// `DELETE url`: what is gone stays gone.
    pub(crate) fn delete(url: Url, units: u32) -> Self {
        Self::new(Method::DELETE, url, Repeat::Harmless, units)
    }

    /// Not sent again after a failure: what it was asked on may be another by then.
    pub(crate) fn once(mut self) -> Self {
        self.once = true;
        self
    }

    pub(crate) fn json(self, body: &Value) -> Self {
        self.body(
            Bytes::from(body.to_string()),
            HeaderValue::from_static("application/json; charset=UTF-8"),
        )
    }

    fn body(mut self, body: Bytes, content_type: HeaderValue) -> Self {
        self.body = Some((body, content_type));
        self
    }

    pub(crate) fn header(mut self, name: &'static str, value: HeaderValue) -> Self {
        self.headers.insert(name, value);
        self
    }

    /// Pays for what follows it too, so that nothing comes between the two.
    pub(crate) fn and_reserve(mut self, units: u32) -> Self {
        self.units += units;
        self
    }

    /// Not sent after `moment`.
    pub(crate) fn leaves_by(mut self, moment: Instant) -> Self {
        self.latest = Some(moment);
        self
    }

    /// A request that ended without a readable answer: one that must not be repeated is in doubt,
    /// unless the connection was never made.
    fn failed(&self, error: GmailError) -> GmailError {
        let never_sent = matches!(error, GmailError::Offline(_) | GmailError::Tls(_));
        if self.repeat == Repeat::Never && !never_sent {
            GmailError::unknown(error)
        } else {
            error
        }
    }
}

/// The Gmail API for one mailbox.
///
/// Create one per account and clone it where it is needed: the clones share the connections, the
/// access tokens, the budget and the limit of requests at a time.
pub struct GmailClient<T> {
    pub(crate) inner: Arc<Inner<T>>,
    priority: Priority,
}

pub(crate) struct Inner<T> {
    pub(crate) http: reqwest::Client,
    pub(crate) config: GmailConfig,
    tokens: T,
    budget: Budget,
    pub(crate) limiter: Limiter,
    /// Held by the batch on its way: two at once would be many requests at once. It is taken only
    /// when the batch is paid for, so that one that waits for its budget holds nobody back.
    batching: Semaphore,
}

impl<T> Clone for GmailClient<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
            priority: self.priority,
        }
    }
}

impl<T> fmt::Debug for GmailClient<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GmailClient")
            .field("config", &self.inner.config)
            .field("priority", &self.priority)
            .finish_non_exhaustive()
    }
}

impl<T> GmailClient<T> {
    /// The same client for work nobody waits for: older mail fetched ahead. It leaves a part of the
    /// budget to what the user does ([`QuotaBudget::reserve`]).
    #[must_use]
    pub fn in_background(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
            priority: Priority::Background,
        }
    }
}

impl<T: AccessTokens> GmailClient<T> {
    /// A client for the mailbox whose access tokens `tokens` gives.
    ///
    /// # Errors
    ///
    /// [`GmailError::HttpClient`] when the HTTP client cannot be set up.
    pub fn new(config: GmailConfig, tokens: T) -> Result<Self, GmailError> {
        let mut builder = reqwest::Client::builder()
            // Google compresses answers only when the agent says "gzip" too
            // (<https://developers.google.com/workspace/gmail/api/guides/performance>).
            .user_agent(concat!("my-mail/", env!("CARGO_PKG_VERSION"), " (gzip)"))
            .connect_timeout(config.connect_timeout)
            // The API does not redirect (a `308` of an upload is no redirect); the token never
            // follows one.
            .redirect(reqwest::redirect::Policy::none());
        builder = if config.endpoint.is_loopback() {
            builder.no_proxy()
        } else {
            builder.https_only(true)
        };
        Ok(Self {
            inner: Arc::new(Inner {
                http: builder.build().map_err(GmailError::HttpClient)?,
                budget: Budget::new(config.budget),
                limiter: Limiter::new(config.max_concurrent_requests),
                config,
                tokens,
                batching: Semaphore::new(1),
            }),
            priority: Priority::User,
        })
    }

    pub(crate) fn me<'a>(&self, segments: impl IntoIterator<Item = &'a str>) -> Url {
        self.inner.config.endpoint.me(segments)
    }

    /// Sends a request and reads its answer as JSON.
    pub(crate) async fn json(&self, call: &Call) -> Result<Answer, GmailError> {
        let opened = self.open(call).await?;
        let status = opened.response.status().as_u16();
        // It was done, whatever becomes of the answer; only what it says can still be lost.
        let body = read_body(opened.response, MAX_ANSWER_BYTES)
            .await
            .map_err(|error| call.failed(error))?;
        let value = serde_json::from_slice(&body)
            .map_err(|_| call.failed(unexpected(status, "the answer is not JSON")))?;
        Ok(Answer { status, value })
    }

    /// `GET` for one thing: `None` when Gmail says it does not exist.
    pub(crate) async fn json_if_there(&self, call: &Call) -> Result<Option<Answer>, GmailError> {
        match self.json(call).await {
            Ok(answer) => Ok(Some(answer)),
            Err(error) if error.is_not_found() => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Sends a request whose answer says nothing but that it was done.
    pub(crate) async fn done(&self, call: &Call) -> Result<(), GmailError> {
        self.open(call).await.map(drop)
    }

    /// Sends a request and gives the header of its answer.
    pub(crate) async fn headers(&self, call: &Call) -> Result<HeaderMap, GmailError> {
        Ok(self.open(call).await?.response.headers().clone())
    }

    /// Sends a request and writes the long value `field` of its answer to `out`, decoded, as it
    /// arrives. Gives the rest of the answer and how many bytes were written, at most `limit`.
    pub(crate) async fn large_field(
        &self,
        call: &Call,
        field: &'static str,
        limit: u64,
        out: &mut (impl AsyncWrite + Unpin + ?Sized),
    ) -> Result<(Answer, u64), GmailError> {
        let mut opened = self.open(call).await?;
        let status = opened.response.status().as_u16();
        let refused = |problem| unexpected(status, problem);
        let mut reader = LargeField::new(field);
        let mut decoded = Vec::new();
        while let Some(chunk) =
            tokio::time::timeout(self.inner.config.request_timeout, opened.response.chunk())
                .await
                .map_err(|_| GmailError::Timeout)?
                .map_err(transport_error)?
        {
            decoded.clear();
            reader.read(&chunk, &mut decoded).map_err(refused)?;
            if reader.length() > limit {
                return Err(refused("the content is larger than it can be"));
            }
            out.write_all(&decoded).await.map_err(GmailError::Write)?;
        }
        out.flush().await.map_err(GmailError::Write)?;
        let length = reader.length();
        let (value, found) = reader.finish().map_err(refused)?;
        // An empty file has no value at all.
        if !found && value["size"].as_u64() != Some(0) {
            return Err(refused("the answer has no content"));
        }
        Ok((Answer { status, value }, length))
    }

    /// Sends a request with an access token. A refused token is given back, a new one taken, and
    /// the request sent once more; a second refusal is reported.
    async fn open(&self, call: &Call) -> Result<Opened<'_>, GmailError> {
        let token = self.inner.tokens.access_token().await?;
        match self.send(call, &token).await {
            Err(GmailError::Unauthorized(_)) => {
                tracing::debug!("Google refused the access token; refreshing it once");
                self.inner.tokens.reject(&token).await;
            }
            done => return done,
        }
        let token = self.inner.tokens.access_token().await?;
        self.send(call, &token).await
    }

    /// Sends one request until it is answered: within the budget and the limit of requests at a
    /// time, with throttling and transient failures retried by the policy.
    async fn send(&self, call: &Call, token: &AccessToken) -> Result<Opened<'_>, GmailError> {
        let policy = self.inner.config.retry;
        let mut retry = 0;
        loop {
            self.inner
                .budget
                .spend(call.units, self.priority, call.latest)
                .await
                .map_err(|_| GmailError::CheckAgain)?;
            let turn = if call.batch {
                self.inner.batching.acquire().await.ok()
            } else {
                None
            };
            let longest_wait = call.latest.map_or(policy.max_delay, |latest| {
                latest.saturating_duration_since(Instant::now())
            });
            let slot = self
                .inner
                .limiter
                .slot(longest_wait)
                .await
                .map_err(|retry_after| GmailError::Paused { retry_after })?;
            if call.latest.is_some_and(|latest| Instant::now() > latest) {
                return Err(GmailError::CheckAgain);
            }
            #[cfg(feature = "test-endpoints")]
            my_mail_auth::guard::local_only(&call.url);
            let limit = self.inner.config.request_timeout;
            let response = match tokio::time::timeout(limit, self.request(call, token).send()).await
            {
                Ok(Ok(response)) => response,
                Ok(Err(error)) => return Err(call.failed(transport_error(error))),
                Err(_) => return Err(call.failed(GmailError::Timeout)),
            };
            if response.status().is_success() {
                return Ok(Opened {
                    response,
                    _slot: slot,
                    _turn: turn,
                });
            }
            let failure = Failure::read(response).await;
            drop((slot, turn));
            if call.once {
                return Err(GmailError::from_answer(failure.error, failure.retry_after));
            }
            let wait = self.after(&failure, call.repeat, retry)?;
            tokio::time::sleep(wait).await;
            retry += 1;
        }
    }

    /// What follows from a failed answer: how long to wait before the request is sent again, or the
    /// error it ends in. A throttled answer holds the whole mailbox back.
    pub(crate) fn after(
        &self,
        failure: &Failure,
        repeat: Repeat,
        retry: u32,
    ) -> Result<Duration, GmailError> {
        let Failure { error, retry_after } = failure;
        let policy = self.inner.config.retry;
        let sorted = || GmailError::from_answer(error.clone(), *retry_after);
        let sending_limit = error.status() == 429 && error.limit() == Limit::Sending;
        let throttled = error.is_throttling() && !error.is_daily_limit() && !sending_limit;
        let failed = matches!(error.status(), 408 | 500 | 502 | 503 | 504);
        let in_doubt = error.status() == 408 || error.status() >= 500;
        if repeat == Repeat::Never && in_doubt {
            return Err(GmailError::unknown(sorted()));
        }
        if !throttled && !failed {
            return Err(sorted());
        }
        let backoff = policy.backoff(retry, Jitter::Longer);
        let wait = retry_after.map_or(backoff, |asked| asked.max(backoff));
        if throttled || retry_after.is_some() {
            self.inner.limiter.pause(wait);
        }
        if (repeat == Repeat::Never && error.status() != 429)
            || retry >= policy.max_retries
            || wait > policy.max_delay
        {
            return Err(sorted());
        }
        tracing::debug!(
            status = error.status(),
            wait_ms = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX),
            retry = retry + 1,
            "Google will be asked again later"
        );
        Ok(wait)
    }

    fn request(&self, call: &Call, token: &AccessToken) -> reqwest::RequestBuilder {
        let builder = self
            .inner
            .http
            .request(call.method.clone(), call.url.clone())
            .bearer_auth(token.expose_secret())
            .header(ACCEPT, "application/json")
            .headers(call.headers.clone())
            .timeout(if call.download {
                LONGEST_DOWNLOAD
            } else {
                self.inner.config.request_timeout
            });
        match &call.body {
            Some((body, content_type)) => builder
                .header(CONTENT_TYPE, content_type.clone())
                .body(body.clone()),
            None if call.method == Method::GET || call.method == Method::DELETE => builder,
            None => builder.header(CONTENT_LENGTH, "0"),
        }
    }

    /// Sends many small requests, in batches, and gives each one's answer in the order asked. Only
    /// for requests that are harmless to repeat: a part that was throttled or failed is sent again
    /// as if it were a request of its own ([`Repeat::Harmless`]).
    ///
    /// # Errors
    ///
    /// A failure of a batch as a whole; what became of the single requests is in the result.
    pub(crate) async fn batch(
        &self,
        requests: &[BatchRequest],
        units_each: u32,
    ) -> Result<Vec<Result<Answer, GmailError>>, GmailError> {
        let Partly { answers, stopped } = self.batch_partly(requests, units_each).await;
        match stopped {
            Some(error) => Err(error),
            None => Ok(answers.into_iter().flatten().collect()),
        }
    }

    /// As [`GmailClient::batch`], for requests that change something: what was answered before a
    /// failure is kept.
    pub(crate) async fn batch_partly(&self, requests: &[BatchRequest], units_each: u32) -> Partly {
        let mut answers: Vec<_> = requests.iter().map(|_| None).collect();
        let size = self.inner.config.batch_size.clamp(1, MAX_BATCH);
        for (requests, answered) in requests.chunks(size).zip(answers.chunks_mut(size)) {
            if let Err(error) = self.one_batch(requests, units_each, answered).await {
                return Partly {
                    answers,
                    stopped: Some(error),
                };
            }
        }
        Partly {
            answers,
            stopped: None,
        }
    }

    /// One batch, asked again until every request in it has its answer in `answers`.
    async fn one_batch(
        &self,
        requests: &[BatchRequest],
        units_each: u32,
        answers: &mut [Option<Result<Answer, GmailError>>],
    ) -> Result<(), GmailError> {
        let mut open: Vec<usize> = (0..requests.len()).collect();
        let mut retry = 0;
        let mut renewed = false;
        while !open.is_empty() {
            let asked: Vec<&BatchRequest> = open.iter().map(|at| &requests[*at]).collect();
            let units = units_each.saturating_mul(u32::try_from(asked.len()).unwrap_or(u32::MAX));
            let token = self.inner.tokens.access_token().await?;
            let parts = self.batch_answer(&asked, units).await?;
            let mut longest = Duration::ZERO;
            let mut again = Vec::new();
            // The token may end between two requests of a batch.
            let refused = |part: &Option<BatchAnswer>| {
                part.as_ref()
                    .is_some_and(|part| part.status == StatusCode::UNAUTHORIZED)
            };
            let renew = !renewed && parts.iter().any(refused);
            if renew {
                renewed = true;
                self.inner.tokens.reject(&token).await;
            }
            for (at, part) in open.into_iter().zip(parts) {
                let failure = match part {
                    _ if renew && refused(&part) => {
                        again.push(at);
                        continue;
                    }
                    Some(part) if part.status.is_success() => {
                        answers[at] = Some(Answer::of_part(&part));
                        continue;
                    }
                    Some(part) => Failure::of_part(&part),
                    None => {
                        // As good as a server that failed: ask again.
                        Failure {
                            error: ServiceError::parse(StatusCode::BAD_GATEWAY, b""),
                            retry_after: None,
                        }
                    }
                };
                match self.after(&failure, Repeat::Harmless, retry) {
                    Ok(wait) => {
                        longest = longest.max(wait);
                        again.push(at);
                    }
                    Err(error) => answers[at] = Some(Err(error)),
                }
            }
            open = again;
            retry += 1;
            tokio::time::sleep(longest).await;
        }
        Ok(())
    }

    /// The answers to one batch, by the number of the request.
    async fn batch_answer(
        &self,
        requests: &[&BatchRequest],
        units: u32,
    ) -> Result<Vec<Option<BatchAnswer>>, GmailError> {
        let boundary = random_boundary();
        let content_type = HeaderValue::from_str(&format!("multipart/mixed; boundary={boundary}"))
            .unwrap_or_else(|_| unreachable!("a boundary of letters and digits"));
        let mut call = Call::post(self.inner.config.endpoint.batch(), Repeat::Harmless, units)
            .body(
                Bytes::from(multipart::write(requests, &boundary)),
                content_type,
            );
        call.batch = true;
        let opened = self.open(&call).await?;
        let status = opened.response.status().as_u16();
        let boundary = opened
            .response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(multipart::boundary)
            .ok_or_else(|| unexpected(status, "the answer is no batch"))?;
        let body = read_body(opened.response, MAX_ANSWER_BYTES).await?;
        multipart::read(&body, &boundary, requests.len(), SystemTime::now())
            .map_err(|problem| unexpected(status, problem))
    }
}

/// A boundary no request holds: 128 random bits.
fn random_boundary() -> String {
    let mut bytes = [0_u8; 16];
    // Without random numbers it is still a boundary: the requests of a batch are paths and JSON on
    // one line each, and none begins with `--batch_`.
    let _ = getrandom::fill(&mut bytes);
    format!("batch_{}", URL_SAFE_NO_PAD.encode(bytes))
}

/// The answers to a batch as far as it came: `None` for a request nobody answered, and then why.
pub(crate) struct Partly {
    pub(crate) answers: Vec<Option<Result<Answer, GmailError>>>,
    pub(crate) stopped: Option<GmailError>,
}

/// A successful answer.
pub(crate) struct Answer {
    pub(crate) status: u16,
    pub(crate) value: Value,
}

impl Answer {
    fn of_part(part: &BatchAnswer) -> Result<Self, GmailError> {
        let status = part.status.as_u16();
        // `204`, or an answer that says nothing.
        if part.body.is_empty() {
            return Ok(Self {
                status,
                value: Value::Null,
            });
        }
        serde_json::from_slice(&part.body)
            .map(|value| Self { status, value })
            .map_err(|_| unexpected(status, "an answer in the batch is not JSON"))
    }

    /// Reads the answer with `parse`.
    pub(crate) fn read<R>(
        &self,
        parse: impl FnOnce(&Value) -> Result<R, &'static str>,
    ) -> Result<R, GmailError> {
        parse(&self.value).map_err(|problem| unexpected(self.status, problem))
    }
}

/// A failed answer.
#[derive(Debug, Clone)]
pub(crate) struct Failure {
    pub(crate) error: ServiceError,
    pub(crate) retry_after: Option<Duration>,
}

impl Failure {
    pub(crate) async fn read(response: reqwest::Response) -> Self {
        let status = response.status();
        let retry_after = retry::retry_after(response.headers(), SystemTime::now());
        // An error answer that cannot be read whole is still an error answer.
        let body = read_body(response, MAX_ERROR_BYTES)
            .await
            .unwrap_or_default();
        Self::new(status, retry_after, &body)
    }

    fn of_part(part: &BatchAnswer) -> Self {
        Self::new(part.status, part.retry_after, &part.body)
    }

    fn new(status: StatusCode, retry_after: Option<Duration>, body: &[u8]) -> Self {
        let error = ServiceError::parse(status, body);
        let retry_after = retry_after.or_else(|| error.wait_in_message(Timestamp::now()));
        Self { error, retry_after }
    }
}

/// A successful answer whose content has not been read yet, and the slot it takes until it has.
struct Opened<'a> {
    response: reqwest::Response,
    _slot: SemaphorePermit<'a>,
    _turn: Option<SemaphorePermit<'a>>,
}

pub(crate) fn unexpected(status: u16, problem: &'static str) -> GmailError {
    GmailError::UnexpectedResponse { status, problem }
}

/// A request that failed without an answer, sorted by what to do about it. The address is dropped
/// from the error first: it holds ids and search words. The rules are crates/graph's:
///
/// - connecting failed with one of rustls' errors underneath: [`GmailError::Tls`];
/// - connecting failed otherwise: [`GmailError::Offline`]. These two alone say that nothing was
///   sent;
/// - no answer in time: [`GmailError::Timeout`];
/// - the answer arrived and could not be decoded: [`GmailError::Decode`];
/// - anything else (the connection broke): [`GmailError::Network`].
pub(crate) fn transport_error(error: reqwest::Error) -> GmailError {
    let error = error.without_url();
    if error.is_connect() {
        if any_cause(&error, <dyn std::error::Error>::is::<rustls::Error>) {
            GmailError::Tls(error)
        } else {
            GmailError::Offline(error)
        }
    } else if error.is_timeout() {
        GmailError::Timeout
    } else if error.is_decode() && !any_cause(&error, <dyn std::error::Error>::is::<hyper::Error>) {
        GmailError::Decode(error)
    } else {
        GmailError::Network(error)
    }
}

/// Whether `test` holds for the error or anything in its source chain. An `io::Error` hides the
/// error it wraps from `source()`, so the walk goes through `get_ref` there.
pub(crate) fn any_cause(
    error: &reqwest::Error,
    test: impl Fn(&(dyn std::error::Error + 'static)) -> bool,
) -> bool {
    let mut current: Option<&(dyn std::error::Error + 'static)> = Some(error);
    for _ in 0..32 {
        let Some(error) = current else {
            return false;
        };
        if test(error) {
            return true;
        }
        current = match error.downcast_ref::<std::io::Error>() {
            Some(io) => io
                .get_ref()
                .map(|inner| inner as &(dyn std::error::Error + 'static)),
            None => error.source(),
        };
    }
    false
}

/// The answer's body, at most `limit` bytes.
pub(crate) async fn read_body(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, GmailError> {
    let status = response.status().as_u16();
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(transport_error)? {
        if body.len() + chunk.len() > limit {
            return Err(unexpected(status, "the answer is too large"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}
