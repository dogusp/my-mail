//! The client of one mailbox: requests, the 401 contract, throttling and the delta rounds.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use my_mail_auth::AccessToken;
use my_mail_model::Timestamp;
use reqwest::StatusCode;
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderValue};
use url::Url;

use crate::GraphEndpoint;
use crate::delta::{self, DeltaLink, NextLink, Page, PageNext, RawNext, Round};
use crate::error::{GraphError, ServiceError};
use crate::folders::{self, FOLDER_SELECT, FolderChange, FolderId, FolderRecord, WellKnownFolder};
use crate::limiter::Limiter;
use crate::messages::{self, MESSAGE_SELECT, MessageChange, MessageId, MessageRecord};
use crate::retry::{self, RetryPolicy};
use crate::tokens::{AccessTokens, Redacted};
use crate::{challenge, profile, text};

/// The largest answer read. A page of 100 messages with their recipients is well under a
/// megabyte; a mailing list with thousands of recipients on every message is not.
const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;
/// The largest error answer read; Graph's are a few hundred bytes.
const MAX_ERROR_BODY_BYTES: usize = 64 * 1024;
/// The most pages [`GraphClient::folder_round`] reads before it gives up: a mailbox has a few
/// hundred folders (Exchange Online warns from 10 000), a page holds up to 100.
const MAX_FOLDER_PAGES: usize = 2_000;
/// The most changes one folder round may hold, replays included, before it is given up: ten
/// times Exchange Online's own folder limit.
const MAX_FOLDER_CHANGES: usize = 100_000;
/// The fewest items a page may hold before it counts as more than was asked for (see
/// [`GraphClient::delta_page`]).
const MIN_PAGE_ITEMS_LIMIT: usize = 1_000;
/// `Prefer: IdType="ImmutableId"`: a message keeps its id when it moves to another folder
/// (<https://learn.microsoft.com/graph/outlook-immutable-id>, which says delta links work with
/// both kinds of id).
const IMMUTABLE_IDS: HeaderValue = HeaderValue::from_static("IdType=\"ImmutableId\"");

/// How the client reaches Microsoft Graph.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct GraphConfig {
    /// Microsoft Graph's address.
    pub endpoint: GraphEndpoint,
    /// How long making a connection may take.
    pub connect_timeout: Duration,
    /// How long one request may take, to the end of its answer.
    pub request_timeout: Duration,
    /// How throttling and transient failures are retried.
    pub retry: RetryPolicy,
    /// How many requests may run at once for the mailbox. Outlook allows four.
    pub max_concurrent_requests: usize,
    /// How many items a delta page should hold at most (`Prefer: odata.maxpagesize`); Graph may
    /// send fewer.
    pub page_size: u32,
}

impl Default for GraphConfig {
    /// Microsoft Graph, 15 s to connect, 60 s per request, the default retries, four requests at
    /// once, pages of 100.
    fn default() -> Self {
        Self {
            endpoint: GraphEndpoint::microsoft(),
            connect_timeout: Duration::from_secs(15),
            request_timeout: Duration::from_secs(60),
            retry: RetryPolicy::default(),
            max_concurrent_requests: 4,
            page_size: 100,
        }
    }
}

impl GraphConfig {
    /// The same configuration for another Graph address.
    #[must_use]
    pub fn with_endpoint(mut self, endpoint: GraphEndpoint) -> Self {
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

    /// The same configuration with another retry policy.
    #[must_use]
    pub fn with_retry(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    /// The same configuration with another page size (at least 1).
    #[must_use]
    pub fn with_page_size(mut self, page_size: u32) -> Self {
        self.page_size = page_size.max(1);
        self
    }

    /// The same configuration with another limit of requests at once (at least 1).
    #[must_use]
    pub fn with_max_concurrent_requests(mut self, limit: usize) -> Self {
        self.max_concurrent_requests = limit.max(1);
        self
    }
}

/// Where a folder delta reads from.
#[derive(Debug, Clone, Copy)]
pub enum FolderDelta<'a> {
    /// A new round from nothing: every folder of the mailbox.
    Start,
    /// The next page of the round.
    Next(&'a NextLink<FolderChange>),
    /// A new round from the link the last one ended with: only what changed.
    Resume(&'a DeltaLink<FolderChange>),
}

/// Which messages a first round reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageWindow {
    /// Every message of the folder, newest first.
    All,
    /// Messages received at or after this moment, newest first
    /// (`$filter=receivedDateTime ge …`). Microsoft: "Applying $filter in a delta query returns
    /// only up to 5,000 messages", and later rounds can still report changes to older ones.
    ReceivedSince(Timestamp),
}

/// Where a message delta reads from.
#[derive(Debug, Clone, Copy)]
pub enum MessageDelta<'a> {
    /// A new round of one folder from nothing.
    Start {
        /// The folder.
        folder: &'a FolderId,
        /// Which messages.
        window: MessageWindow,
    },
    /// The next page of the round.
    Next(&'a NextLink<MessageChange>),
    /// A new round from the link the last one ended with: only what changed.
    Resume(&'a DeltaLink<MessageChange>),
}

/// The well-known folders a mailbox has, by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WellKnownFolders(BTreeMap<WellKnownFolder, FolderId>);

impl WellKnownFolders {
    /// The id of `folder`; `None` when the mailbox does not have it.
    #[must_use]
    pub fn get(&self, folder: WellKnownFolder) -> Option<&FolderId> {
        self.0.get(&folder)
    }

    /// Which well-known folder `id` is, if any.
    #[must_use]
    pub fn which(&self, id: &FolderId) -> Option<WellKnownFolder> {
        self.0
            .iter()
            .find_map(|(folder, known)| (known == id).then_some(*folder))
    }

    /// Every well-known folder found, in [`WellKnownFolder`]'s order.
    pub fn iter(&self) -> impl Iterator<Item = (WellKnownFolder, &FolderId)> {
        self.0.iter().map(|(folder, id)| (*folder, id))
    }
}

/// Whether a request is a delta round, where `410 Gone` means "start the round again".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Request {
    Plain,
    Delta,
}

/// Microsoft Graph for one mailbox.
///
/// Create one per account and clone it where it is needed: the clones share the connection pool,
/// the access tokens and the mailbox's limit of four requests at a time.
pub struct GraphClient<T> {
    inner: Arc<Inner<T>>,
}

struct Inner<T> {
    http: reqwest::Client,
    config: GraphConfig,
    tokens: T,
    limiter: Limiter,
    page_size: HeaderValue,
}

impl<T> Clone for GraphClient<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<T> fmt::Debug for GraphClient<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GraphClient")
            .field("config", &self.inner.config)
            .field("tokens", &Redacted)
            .finish_non_exhaustive()
    }
}

impl<T: AccessTokens> GraphClient<T> {
    /// A client for the mailbox whose access tokens `tokens` gives.
    ///
    /// # Errors
    ///
    /// [`GraphError::HttpClient`] when the HTTP client cannot be set up (no TLS roots).
    pub fn new(config: GraphConfig, tokens: T) -> Result<Self, GraphError> {
        let mut builder = reqwest::Client::builder()
            .user_agent(concat!("my-mail/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(config.connect_timeout)
            .timeout(config.request_timeout)
            // Graph's mail endpoints do not redirect; the token must never follow one elsewhere.
            .redirect(reqwest::redirect::Policy::none());
        if config.endpoint.is_loopback() {
            builder = builder.no_proxy();
        } else {
            builder = builder.https_only(true);
        }
        let http = builder.build().map_err(GraphError::HttpClient)?;
        let page_size =
            HeaderValue::from_str(&format!("odata.maxpagesize={}", config.page_size.max(1)))
                .unwrap_or_else(|_| unreachable!("digits are a valid header value"));
        Ok(Self {
            inner: Arc::new(Inner {
                http,
                limiter: Limiter::new(config.max_concurrent_requests),
                config,
                tokens,
                page_size,
            }),
        })
    }

    /// The id of a well-known folder (`GET /me/mailFolders/{name}?$select=id`), or `None` when
    /// the mailbox does not have it (`404`, item not found).
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found"; a mailbox Graph cannot reach
    /// ([`ErrorKind::MailboxUnavailable`](crate::ErrorKind::MailboxUnavailable)) is an error, not
    /// a missing folder.
    pub async fn well_known_folder(
        &self,
        folder: WellKnownFolder,
    ) -> Result<Option<FolderId>, GraphError> {
        let mut url = self
            .inner
            .config
            .endpoint
            .me(["mailFolders", folder.graph_name()]);
        url.query_pairs_mut().append_pair("$select", "id");
        let Some(body) = self.get_item(url, &[]).await? else {
            return Ok(None);
        };
        let value: serde_json::Value = serde_json::from_slice(&body.bytes)
            .map_err(|_| unexpected(body.status, "the answer is not JSON"))?;
        value
            .get("id")
            .and_then(serde_json::Value::as_str)
            .and_then(FolderId::from_stored)
            .map(Some)
            .ok_or_else(|| unexpected(body.status, "the folder in the answer has no usable id"))
    }

    /// One folder by its id (`GET /me/mailFolders/{id}`), with the fields a folder delta asks
    /// for; `None` when it does not exist (any more).
    ///
    /// For an update of a folder the store does not know: a delta update may carry only what
    /// changed ([`FolderChange::Upsert`]), and such a record is never stored as a whole folder.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found".
    pub async fn fetch_folder(&self, id: &FolderId) -> Result<Option<FolderRecord>, GraphError> {
        let mut url = self.inner.config.endpoint.me(["mailFolders", id.as_str()]);
        url.query_pairs_mut().append_pair("$select", FOLDER_SELECT);
        let Some(body) = self.get_item(url, &[]).await? else {
            return Ok(None);
        };
        let value: serde_json::Value = serde_json::from_slice(&body.bytes)
            .map_err(|_| unexpected(body.status, "the answer is not JSON"))?;
        match folders::parse_folder(&value).map_err(|problem| unexpected(body.status, problem))? {
            FolderChange::Upsert(record) => Ok(Some(record)),
            FolderChange::Removed { .. } => Ok(None),
        }
    }

    /// One message by its id (`GET /me/messages/{id}`), with the list's fields and immutable
    /// ids; `None` when it does not exist (any more).
    ///
    /// For an update of a message the store does not know: a delta update may carry only what
    /// changed ([`MessageChange::Upsert`]), and such a record is never stored as a whole
    /// message.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found".
    pub async fn fetch_message(&self, id: &MessageId) -> Result<Option<MessageRecord>, GraphError> {
        let mut url = self.inner.config.endpoint.me(["messages", id.as_str()]);
        url.query_pairs_mut().append_pair("$select", MESSAGE_SELECT);
        let Some(body) = self.get_item(url, &[IMMUTABLE_IDS]).await? else {
            return Ok(None);
        };
        let value: serde_json::Value = serde_json::from_slice(&body.bytes)
            .map_err(|_| unexpected(body.status, "the answer is not JSON"))?;
        match messages::parse_message(&value).map_err(|problem| unexpected(body.status, problem))? {
            MessageChange::Upsert(record) => Ok(Some(*record)),
            MessageChange::Removed { .. } => Ok(None),
        }
    }

    /// The addresses the mailbox receives mail at, the main one first, as the user's profile lists
    /// them (`GET /me?$select=mail,proxyAddresses`, which the `User.Read` permission allows).
    ///
    /// `proxyAddresses` ("a list of mail addresses for a user that are tied to a single mailbox")
    /// exists for work and school accounts; a personal account answers without it, and then only
    /// the main address is known. The user's `otherMails` are left out: they are contact
    /// addresses elsewhere, not addresses of this mailbox. The addresses are Microsoft's text,
    /// cleaned like a message's; the caller checks them before treating them as addresses.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`].
    pub async fn mailbox_addresses(&self) -> Result<Vec<String>, GraphError> {
        let mut url = self.inner.config.endpoint.me([]);
        url.query_pairs_mut()
            .append_pair("$select", profile::PROFILE_SELECT);
        let body = self.get(url, Request::Plain, &[]).await?;
        let value: serde_json::Value = serde_json::from_slice(&body.bytes)
            .map_err(|_| unexpected(body.status, "the answer is not JSON"))?;
        profile::parse_addresses(&value).map_err(|problem| unexpected(body.status, problem))
    }

    /// `GET url` for one item: `None` when Graph says it does not exist.
    async fn get_item(&self, url: Url, prefer: &[HeaderValue]) -> Result<Option<Body>, GraphError> {
        match self.get(url, Request::Plain, prefer).await {
            Ok(body) => Ok(Some(body)),
            Err(error) if error.is_missing_item() => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The ids of several well-known folders, asked at once (within the mailbox's limit).
    /// Folder ids never change, so this is asked once per account.
    ///
    /// # Errors
    ///
    /// The first [`GraphError`] but "not found" (a missing folder is left out).
    pub async fn well_known_folders(
        &self,
        folders: &[WellKnownFolder],
    ) -> Result<WellKnownFolders, GraphError> {
        let answers = futures_util::future::join_all(
            folders
                .iter()
                .map(|folder| async move { (*folder, self.well_known_folder(*folder).await) }),
        )
        .await;
        let mut found = BTreeMap::new();
        for (folder, answer) in answers {
            if let Some(id) = answer? {
                found.insert(folder, id);
            }
        }
        Ok(WellKnownFolders(found))
    }

    /// One page of the mailbox's folders (`GET /me/mailFolders/delta`).
    ///
    /// A delta round covers the whole mailbox, not one level: Microsoft describes it as the mail
    /// folders "added, deleted, or removed from the user's mailbox", unlike listing
    /// `/me/mailFolders`, which "doesn't return all mail folders in a mailbox, only the child
    /// folders of the root folder". The tree is built from each folder's `parentFolderId`.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; [`ErrorKind::DeltaExpired`](crate::ErrorKind::DeltaExpired) means the
    /// round must start again from [`FolderDelta::Start`].
    pub async fn folder_delta(
        &self,
        from: FolderDelta<'_>,
    ) -> Result<Page<FolderChange>, GraphError> {
        let url = match from {
            FolderDelta::Start => {
                let mut url = self.inner.config.endpoint.me(["mailFolders", "delta"]);
                url.query_pairs_mut().append_pair("$select", FOLDER_SELECT);
                url
            }
            FolderDelta::Next(link) => self.stored(link.url())?,
            FolderDelta::Resume(link) => self.stored(link.url())?,
        };
        self.delta_page(url, &[], folders::parse_folder).await
    }

    /// A whole folder round, read to its end: from nothing, or from the link the last round
    /// ended with. Folders are few, so the round is read in one go.
    ///
    /// # Errors
    ///
    /// As [`GraphClient::folder_delta`]; a round that never ends (Graph sending a next link it
    /// sent before, more than 2 000 pages or more than 100 000 changes) is
    /// [`GraphError::EndlessRound`].
    pub async fn folder_round(
        &self,
        since: Option<&DeltaLink<FolderChange>>,
    ) -> Result<Round<FolderChange>, GraphError> {
        let mut page = match since {
            Some(link) => self.folder_delta(FolderDelta::Resume(link)).await?,
            None => self.folder_delta(FolderDelta::Start).await?,
        };
        let mut changes = Vec::new();
        let mut seen = HashSet::new();
        for read in 1..=MAX_FOLDER_PAGES {
            changes.append(&mut page.changes);
            if changes.len() > MAX_FOLDER_CHANGES {
                return Err(GraphError::EndlessRound);
            }
            match page.next {
                PageNext::Done(delta_link) => {
                    return Ok(Round {
                        changes,
                        delta_link,
                    });
                }
                PageNext::More(next) => {
                    if read == MAX_FOLDER_PAGES || !seen.insert(next.as_str().to_owned()) {
                        return Err(GraphError::EndlessRound);
                    }
                    page = self.folder_delta(FolderDelta::Next(&next)).await?;
                }
            }
        }
        unreachable!("the last page either ends the round or is refused")
    }

    /// One page of a folder's messages (`GET /me/mailFolders/{id}/messages/delta`), with the
    /// list's `$select`, newest first (`$orderby=receivedDateTime desc`, the one order Microsoft
    /// supports) and immutable ids. Read page after page until [`PageNext::Done`]; keep its link
    /// for the next round.
    ///
    /// The caller bounds that loop: a folder's round is as long as the folder, so there is no
    /// fixed limit here, but a next link Graph already sent, or more pages than the folder's
    /// message count allows, means the round does not end; restart it from
    /// [`MessageDelta::Start`] later.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; [`ErrorKind::DeltaExpired`](crate::ErrorKind::DeltaExpired) means the
    /// folder must be read again from [`MessageDelta::Start`], keeping what is stored until the
    /// new round is in; [`ErrorKind::NotFound`](crate::ErrorKind::NotFound) means the folder is
    /// gone.
    pub async fn message_delta(
        &self,
        from: MessageDelta<'_>,
    ) -> Result<Page<MessageChange>, GraphError> {
        let url = match from {
            MessageDelta::Start { folder, window } => {
                let mut url = self.inner.config.endpoint.me([
                    "mailFolders",
                    folder.as_str(),
                    "messages",
                    "delta",
                ]);
                {
                    let mut query = url.query_pairs_mut();
                    query
                        .append_pair("$select", MESSAGE_SELECT)
                        .append_pair("$orderby", "receivedDateTime desc");
                    if let MessageWindow::ReceivedSince(since) = window {
                        query.append_pair(
                            "$filter",
                            &format!("receivedDateTime ge {}", text::format_timestamp(since)),
                        );
                    }
                }
                url
            }
            MessageDelta::Next(link) => self.stored(link.url())?,
            MessageDelta::Resume(link) => self.stored(link.url())?,
        };
        self.delta_page(url, &[IMMUTABLE_IDS], messages::parse_message)
            .await
    }

    /// Reads one delta page at `url` and its items with `parse`.
    ///
    /// A page holds at most what `Prefer: odata.maxpagesize` asked for, which Graph may lower
    /// but not raise; one with more than ten times that (and at least 1 000) is refused rather
    /// than read, whatever its size in bytes.
    async fn delta_page<C>(
        &self,
        url: Url,
        prefer: &[HeaderValue],
        parse: fn(&serde_json::Value) -> Result<C, &'static str>,
    ) -> Result<Page<C>, GraphError> {
        let mut preferences = vec![self.inner.page_size.clone()];
        preferences.extend_from_slice(prefer);
        let body = self.get(url, Request::Delta, &preferences).await?;
        let status = body.status;
        let frame =
            delta::parse_frame(&body.bytes).map_err(|problem| unexpected(status, problem))?;
        let most = usize::try_from(self.inner.config.page_size)
            .unwrap_or(usize::MAX)
            .saturating_mul(10)
            .max(MIN_PAGE_ITEMS_LIMIT);
        if frame.items.len() > most {
            return Err(unexpected(
                status,
                "the page holds far more items than asked for",
            ));
        }
        let changes = frame
            .items
            .iter()
            .map(parse)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|problem| unexpected(status, problem))?;
        let next = match frame.next {
            RawNext::More(url) => PageNext::More(NextLink::new(self.checked_answer_link(url)?)),
            RawNext::Done(url) => PageNext::Done(DeltaLink::new(self.checked_answer_link(url)?)),
        };
        Ok(Page { changes, next })
    }

    /// A link from an answer, if the token may follow it.
    fn checked_answer_link(&self, url: Url) -> Result<Url, GraphError> {
        if self.inner.config.endpoint.owns(&url) {
            Ok(url)
        } else {
            Err(GraphError::ForeignLink)
        }
    }

    /// A link the caller kept, if it is under the configured Graph address: one stored for
    /// another address is unusable, and the round starts again.
    fn stored(&self, url: &Url) -> Result<Url, GraphError> {
        if self.inner.config.endpoint.owns(url) {
            Ok(url.clone())
        } else {
            Err(GraphError::InvalidLink)
        }
    }

    /// `GET url` with an access token, following auth's contract for a refused token: reject
    /// it, take a new one, send once more, and report a second refusal. A refusal with a claims
    /// challenge is reported at once: no refresh can answer it.
    async fn get(
        &self,
        url: Url,
        request: Request,
        prefer: &[HeaderValue],
    ) -> Result<Body, GraphError> {
        // Every address is checked once more here: the token never leaves Microsoft Graph.
        if !self.inner.config.endpoint.owns(&url) {
            return Err(GraphError::ForeignLink);
        }
        let token = self.inner.tokens.access_token().await?;
        match self.send(&url, &token, request, prefer).await? {
            Answer::Body(body) => return Ok(body),
            Answer::Unauthorized {
                error,
                claims: Some(claims),
            } => {
                tracing::debug!("Microsoft Graph asked for more claims; the account must sign in");
                return Err(GraphError::Unauthorized {
                    error,
                    claims: Some(claims),
                });
            }
            Answer::Unauthorized { claims: None, .. } => {
                tracing::debug!("Microsoft Graph refused the access token; refreshing it once");
                self.inner.tokens.reject(&token).await;
            }
        }
        let token = self.inner.tokens.access_token().await?;
        match self.send(&url, &token, request, prefer).await? {
            Answer::Body(body) => Ok(body),
            Answer::Unauthorized { error, claims } => {
                Err(GraphError::Unauthorized { error, claims })
            }
        }
    }

    /// Sends one request until it is answered: throttling and transient failures are retried by
    /// the policy, within the mailbox's limit.
    async fn send(
        &self,
        url: &Url,
        token: &AccessToken,
        request: Request,
        prefer: &[HeaderValue],
    ) -> Result<Answer, GraphError> {
        let policy = self.inner.config.retry;
        let mut retry = 0;
        loop {
            let slot = self
                .inner
                .limiter
                .slot(policy.max_delay)
                .await
                .map_err(|left| GraphError::MailboxPaused { retry_after: left })?;
            let mut builder = self
                .inner
                .http
                .get(url.clone())
                .bearer_auth(token.expose_secret())
                .header(ACCEPT, "application/json")
                // Microsoft lists it as required for the delta functions, even on a GET.
                .header(CONTENT_TYPE, "application/json");
            for preference in prefer {
                builder = builder.header("Prefer", preference.clone());
            }
            #[cfg(feature = "test-endpoints")]
            my_mail_auth::guard::local_only(url);
            let response = builder.send().await.map_err(transport_error)?;
            let status = response.status();
            if status.is_success() {
                let bytes = read_body(response, MAX_BODY_BYTES).await?;
                drop(slot);
                return Ok(Answer::Body(Body {
                    status: status.as_u16(),
                    bytes,
                }));
            }
            let retry_after = retry::retry_after(response.headers(), SystemTime::now());
            let claims = challenge::claims(response.headers());
            // An error answer that cannot be read whole is still an error answer.
            let body = read_body(response, MAX_ERROR_BODY_BYTES)
                .await
                .unwrap_or_default();
            drop(slot);
            let error = ServiceError::parse(status, &body);
            if status == StatusCode::UNAUTHORIZED {
                return Ok(Answer::Unauthorized { error, claims });
            }
            if !retry::is_retryable(status) {
                return Err(GraphError::from_answer(
                    error,
                    request == Request::Delta,
                    retry_after,
                ));
            }
            // Never sooner than our own back-off: "0 seconds", or a date that has passed, would
            // be a loop.
            let backoff = policy.backoff(retry, retry::jitter());
            let wait = retry_after.map_or(backoff, |asked| asked.max(backoff));
            if retry::is_throttling(status) || retry_after.is_some() {
                // Microsoft counts every request of a throttled client: hold the whole mailbox.
                self.inner.limiter.pause(wait);
            }
            if retry >= policy.max_retries || wait > policy.max_delay {
                return Err(GraphError::from_answer(
                    error,
                    request == Request::Delta,
                    retry_after,
                ));
            }
            let wait = if retry_after.is_some() {
                retry::spread(wait, retry::jitter())
            } else {
                wait
            };
            tracing::debug!(
                status = status.as_u16(),
                wait_ms = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX),
                retry = retry + 1,
                "Microsoft Graph asked to try again later"
            );
            tokio::time::sleep(wait).await;
            retry += 1;
        }
    }
}

/// A successful answer.
struct Body {
    status: u16,
    bytes: Vec<u8>,
}

/// What one request came back with.
enum Answer {
    Body(Body),
    Unauthorized {
        error: ServiceError,
        claims: Option<String>,
    },
}

fn unexpected(status: u16, problem: &'static str) -> GraphError {
    GraphError::UnexpectedResponse { status, problem }
}

/// A request that failed without an answer, sorted by what to do about it. The address is
/// dropped from the error first: it holds folder ids and delta tokens, and the error may be
/// logged or shown under "Details".
///
/// - The TLS handshake failed or the certificate was refused ([`GraphError::Tls`]): looked for
///   in the whole source chain, as reqwest reports it as a failure to connect.
/// - No connection at all: [`GraphError::Offline`].
/// - Connected, but no answer in time: [`GraphError::Timeout`].
/// - The answer could not be decoded: [`GraphError::Decode`].
/// - Anything else (the connection broke): [`GraphError::Network`].
fn transport_error(error: reqwest::Error) -> GraphError {
    let error = error.without_url();
    if is_tls(&error) {
        GraphError::Tls(error)
    } else if error.is_connect() {
        GraphError::Offline(error)
    } else if error.is_timeout() {
        GraphError::Timeout(error)
    } else if error.is_decode() {
        GraphError::Decode(error)
    } else {
        GraphError::Network(error)
    }
}

/// Whether rustls failed somewhere in the error's source chain. An `io::Error` hides the error
/// it wraps from `source()` (it returns that error's own source, skipping it), so the walk goes
/// through `get_ref` there; reqwest's chain for a failed handshake is two `io::Error`s deep.
fn is_tls(error: &reqwest::Error) -> bool {
    let mut current: Option<&(dyn std::error::Error + 'static)> = Some(error);
    for _ in 0..32 {
        let Some(error) = current else {
            return false;
        };
        if error.is::<rustls::Error>() {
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
async fn read_body(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>, GraphError> {
    let status = response.status().as_u16();
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(transport_error)? {
        if body.len() + chunk.len() > limit {
            return Err(GraphError::UnexpectedResponse {
                status,
                problem: "the answer is too large",
            });
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_configuration_keeps_its_limits() {
        let config = GraphConfig::default();
        assert_eq!(config.max_concurrent_requests, 4);
        assert_eq!(config.page_size, 100);
        assert_eq!(config.endpoint, GraphEndpoint::microsoft());
        let config = config
            .with_page_size(0)
            .with_max_concurrent_requests(0)
            .with_timeouts(Duration::from_secs(1), Duration::from_secs(2))
            .with_retry(RetryPolicy::new(
                1,
                Duration::from_millis(1),
                Duration::from_millis(2),
            ));
        assert_eq!(config.page_size, 1);
        assert_eq!(config.max_concurrent_requests, 1);
        assert_eq!(config.connect_timeout, Duration::from_secs(1));
        assert_eq!(config.request_timeout, Duration::from_secs(2));
        assert_eq!(config.retry.max_retries, 1);
    }

    #[test]
    fn well_known_folders_are_looked_up_both_ways() {
        let inbox = FolderId::from_stored("inbox-id").unwrap();
        let folders = WellKnownFolders(BTreeMap::from([
            (WellKnownFolder::Inbox, inbox.clone()),
            (
                WellKnownFolder::Root,
                FolderId::from_stored("root-id").unwrap(),
            ),
        ]));
        assert_eq!(folders.get(WellKnownFolder::Inbox), Some(&inbox));
        assert_eq!(folders.get(WellKnownFolder::Archive), None);
        assert_eq!(folders.which(&inbox), Some(WellKnownFolder::Inbox));
        assert_eq!(
            folders.which(&FolderId::from_stored("other").unwrap()),
            None
        );
        let order: Vec<WellKnownFolder> = folders.iter().map(|(folder, _)| folder).collect();
        assert_eq!(order, [WellKnownFolder::Root, WellKnownFolder::Inbox]);
    }
}
