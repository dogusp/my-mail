//! The client of one mailbox: requests, the 401 contract, throttling and the delta rounds.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime};

use base64::Engine as _;
use bytes::Bytes;
use my_mail_auth::AccessToken;
use my_mail_model::Timestamp;
use my_mail_web::RetryPolicy;
use reqwest::header::{ACCEPT, CONTENT_LENGTH, CONTENT_TYPE, HeaderValue};
use reqwest::{Method, StatusCode};
use tokio::sync::{Semaphore, SemaphorePermit};
use tokio::time::Instant;
use url::Url;

use crate::GraphEndpoint;
use crate::delta::{self, DeltaLink, NextLink, Page, PageNext, RawNext, Round};
use crate::error::{GraphError, ServiceError};
use crate::folders::{self, FOLDER_SELECT, FolderChange, FolderId, FolderRecord, WellKnownFolder};
use crate::in_hand::InHand;
use crate::limiter::Limiter;
use crate::messages::{self, MESSAGE_SELECT, MessageChange, MessageId, MessageRecord};
use crate::pages::{ListPage, parse_list};
use crate::retry;
use crate::tokens::{AccessTokens, Redacted};
use crate::{challenge, profile, text};

/// The largest answer read. A page of 100 messages with their recipients is well under a
/// megabyte; a mailing list with thousands of recipients on every message is not.
const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;
/// What is said of an answer that is longer.
const TOO_LARGE: &str = "the answer is too large";
/// The largest error answer read; Graph's are a few hundred bytes.
pub(crate) const MAX_ERROR_BODY_BYTES: usize = 64 * 1024;
/// The longest a download may take in all; what ends one that hangs is
/// [`GraphConfig::request_timeout`], applied to each wait.
const LONGEST_DOWNLOAD: Duration = Duration::from_hours(24);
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
pub(crate) const IMMUTABLE_IDS: HeaderValue = HeaderValue::from_static("IdType=\"ImmutableId\"");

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
    /// How long one request that carries a file, or a part of one, may take: up to 4 MB have to
    /// get through a slow connection.
    pub upload_timeout: Duration,
    /// How throttling and transient failures are retried.
    pub retry: RetryPolicy,
    /// How many requests may run at once for the mailbox. Outlook allows four.
    pub max_concurrent_requests: usize,
    /// How many items a delta page should hold at most (`Prefer: odata.maxpagesize`); Graph may
    /// send fewer.
    pub page_size: u32,
}

impl Default for GraphConfig {
    /// Microsoft Graph, 15 s to connect, 60 s per request (five minutes with a file), the default
    /// retries, four requests at once, pages of 100.
    fn default() -> Self {
        Self {
            endpoint: GraphEndpoint::microsoft(),
            connect_timeout: Duration::from_secs(15),
            request_timeout: Duration::from_secs(60),
            upload_timeout: Duration::from_mins(5),
            retry: retry::POLICY,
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

    /// The same configuration with another time limit for requests that carry a file.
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

    /// How many of the requests at a time may be downloads: half of them.
    pub(crate) fn max_downloads(&self) -> usize {
        (self.max_concurrent_requests / 2).max(1)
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
pub(crate) enum Request {
    Plain,
    Delta,
    /// The raw content of an item (`/$value`), read as it arrives: its answer is not JSON, and
    /// may take longer than any other request.
    Content,
}

/// Whether a request may be sent again when nobody knows what became of it: the connection broke
/// after it was sent, the answer did not come in time, or the server failed (`408`, any `5xx`) at a
/// point it does not tell.
///
/// Two answers are never in doubt, whatever the request: throttling (`429`, `509`) and a refused
/// token (`401`) turn a request away before anything is done, so it is always sent again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Repeat {
    /// Doing it twice is doing it once: reading, setting a value, moving to a given folder,
    /// deleting. Sent again after a transient failure.
    Harmless,
    /// Doing it twice does it twice: sending a message, creating or copying something. Never sent
    /// again when in doubt; the request then ends in [`GraphError::OutcomeUnknown`], and the
    /// caller finds out before it asks again.
    Never,
    /// Doing it twice is doing it once, but it is right only because of what was found out just
    /// before (deleting for good what is still in Deleted Items, writing over a draft nobody changed). Sent at most once and only soon
    /// after that ([`CHECK_HOLDS`], or the moment its caller names: [`Call::leaves_by`], [`Call::not_after`]), whatever the
    /// answer: turned away or late, it is not done, and the caller finds out again before it asks again.
    Checked,
}

/// How long a look at the server is taken to hold: what rests on it (writing over a draft, sending it) leaves
/// within this time or not at all. Another device may change it meanwhile and nobody would see that, so it is
/// enough for the request to leave, and not for a token to be renewed or for others to be done.
pub const CHECK_HOLDS: Duration = Duration::from_secs(3);

/// One request to Microsoft Graph.
pub(crate) struct Call {
    method: Method,
    url: Url,
    prefer: Vec<HeaderValue>,
    body: Option<Bytes>,
    /// What the body is: JSON, or `text/plain` for a message as it travels, in base64.
    media_type: &'static str,
    kind: Request,
    repeat: Repeat,
    /// How many of the mailbox's requests it counts as (a batch is run by Graph up to four
    /// requests at a time).
    weight: usize,
    upload: bool,
    /// With `ConsistencyLevel: eventual`, which searching the directory needs.
    eventual: bool,
    /// Texts too long for an answer are left out of it instead of refusing it ([`shortened`]).
    shortens: bool,
    /// Not sent after this moment.
    latest: Option<Instant>,
    /// Not waited for after this moment.
    answer_by: Option<Instant>,
}

impl Call {
    fn new(method: Method, url: Url, repeat: Repeat) -> Self {
        Self {
            method,
            url,
            prefer: Vec::new(),
            body: None,
            media_type: "application/json",
            kind: Request::Plain,
            repeat,
            weight: 1,
            upload: false,
            eventual: false,
            shortens: false,
            latest: (repeat == Repeat::Checked).then(|| Instant::now() + CHECK_HOLDS),
            answer_by: None,
        }
    }

    /// `GET url`.
    pub(crate) fn get(url: Url) -> Self {
        Self::new(Method::GET, url, Repeat::Harmless)
    }

    /// `POST url`; what a repetition would do is each operation's own.
    pub(crate) fn post(url: Url, repeat: Repeat) -> Self {
        Self::new(Method::POST, url, repeat)
    }

    /// `PATCH url`: it sets values, so doing it twice changes nothing ([`Repeat::Harmless`]), unless
    /// somebody else may have set them in between and must not be written over ([`Repeat::Checked`]).
    pub(crate) fn patch(url: Url, repeat: Repeat) -> Self {
        Self::new(Method::PATCH, url, repeat)
    }

    /// `DELETE url`: what is gone stays gone.
    pub(crate) fn delete(url: Url) -> Self {
        Self::new(Method::DELETE, url, Repeat::Harmless)
    }

    /// The same where it may only go because of what was found out just before ([`Repeat::Checked`]).
    pub(crate) fn delete_checked(url: Url) -> Self {
        Self::new(Method::DELETE, url, Repeat::Checked)
    }

    /// With a JSON body.
    pub(crate) fn json(mut self, body: &serde_json::Value) -> Self {
        self.body = Some(Bytes::from(body.to_string()));
        self
    }

    /// With a whole message, which Microsoft takes in base64.
    pub(crate) fn mime(mut self, message: &[u8]) -> Self {
        self.body = Some(Bytes::from(
            base64::engine::general_purpose::STANDARD.encode(message),
        ));
        self.media_type = "text/plain";
        self.upload()
    }

    /// With a `Prefer` preference.
    pub(crate) fn prefer(mut self, preference: HeaderValue) -> Self {
        self.prefer.push(preference);
        self
    }

    /// Counting as `weight` of the mailbox's requests at a time.
    pub(crate) fn weight(mut self, weight: usize) -> Self {
        self.weight = weight;
        self
    }

    /// Answered from the directory's search index (`ConsistencyLevel: eventual`), which may be a little behind.
    pub(crate) fn eventual(mut self) -> Self {
        self.eventual = true;
        self
    }

    /// Not sent after `moment`, and given up then if there is no answer.
    pub(crate) fn not_after(mut self, moment: Instant) -> Self {
        self.latest = Some(moment);
        self.answer_by = Some(moment);
        self
    }

    /// Not sent after `moment`; its answer is waited for as long as any other's.
    pub(crate) fn leaves_by(mut self, moment: Instant) -> Self {
        self.latest = Some(moment);
        self
    }

    /// Carrying a file: with [`GraphConfig::upload_timeout`] to get through.
    pub(crate) fn upload(mut self) -> Self {
        self.upload = true;
        self
    }
}

/// Microsoft Graph for one mailbox.
///
/// Create one per account and clone it where it is needed: the clones share the connection pool,
/// the access tokens and the mailbox's limit of four requests at a time.
pub struct GraphClient<T> {
    pub(crate) inner: Arc<Inner<T>>,
    /// Got in advance ([`GraphClient::in_hand`]).
    pub(crate) in_hand: Option<Arc<InHand>>,
}

pub(crate) struct Inner<T> {
    pub(crate) http: reqwest::Client,
    pub(crate) config: GraphConfig,
    pub(crate) tokens: T,
    pub(crate) limiter: Limiter,
    /// How many items a delta page is asked to hold, and one whose items bring their whole text. Lowered when a
    /// page was too large to read.
    page_items: PageSize,
    whole_items: PageSize,
    pub(crate) downloads: Semaphore,
    /// Held by the batch on its way: each may take all of the mailbox's requests.
    pub(crate) batching: Semaphore,
}

impl<T> Clone for GraphClient<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
            in_hand: self.in_hand.clone(),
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
        let page_items = config.page_size.max(1);
        // At least one request at a time stays free for everything that is not a download.
        let downloads = Semaphore::new(config.max_downloads());
        Ok(Self {
            inner: Arc::new(Inner {
                http,
                limiter: Limiter::new(config.max_concurrent_requests),
                config,
                tokens,
                page_items: PageSize::new(page_items),
                whole_items: PageSize::new(page_items),
                downloads,
                batching: Semaphore::new(1),
            }),
            in_hand: None,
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
    pub(crate) async fn get_item(
        &self,
        url: Url,
        prefer: &[HeaderValue],
    ) -> Result<Option<Body>, GraphError> {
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
    pub(crate) async fn delta_page<C>(
        &self,
        url: Url,
        prefer: &[HeaderValue],
        parse: fn(&serde_json::Value) -> Result<C, &'static str>,
    ) -> Result<Page<C>, GraphError> {
        self.page_of(url, prefer, parse, &self.inner.page_items, false)
            .await
    }

    /// The same for items that come with their whole text (events, contacts). When a page is larger than an answer
    /// may be, it is asked for again with fewer items, down to one, and so are the next few. One item that is too
    /// large by itself is given to `parse` as its id alone, so that everything behind it is read all the same.
    pub(crate) async fn whole_items_page<C>(
        &self,
        url: Url,
        prefer: &[HeaderValue],
        parse: fn(&serde_json::Value) -> Result<C, &'static str>,
    ) -> Result<Page<C>, GraphError> {
        self.page_of(url, prefer, parse, &self.inner.whole_items, true)
            .await
    }

    /// A page of whole items of an ordinary list (not of a delta round): the items as they came, and the link to the next page. One that is
    /// too large by itself is there as its id alone.
    pub(crate) async fn whole_items_list(
        &self,
        url: Url,
        prefer: &[HeaderValue],
    ) -> Result<ListPage, GraphError> {
        let (body, shortens) = self
            .sized(url, prefer, &self.inner.whole_items, true)
            .await?;
        let page = parse_list(&body.bytes).map_err(|problem| unexpected(body.status, problem))?;
        let items = page.items.into_iter().map(|item| {
            if shortens && is_shortened(&item) {
                serde_json::json!({ "id": item.get("id") })
            } else {
                item
            }
        });
        Ok(ListPage {
            items: items.collect(),
            next: page
                .next
                .map(|link| self.checked_answer_link(link))
                .transpose()?,
        })
    }

    /// Asks for a page, with fewer items when it is larger than an answer may be. The flag says that texts were left out of it.
    async fn sized(
        &self,
        url: Url,
        prefer: &[HeaderValue],
        size: &PageSize,
        leaves_out: bool,
    ) -> Result<(Body, bool), GraphError> {
        let mut shortens = false;
        let body = loop {
            let asked = size.now();
            let mut preferences = vec![
                HeaderValue::from_str(&format!("odata.maxpagesize={asked}"))
                    .unwrap_or_else(|_| unreachable!("digits are a valid header value")),
            ];
            preferences.extend_from_slice(prefer);
            let mut call = Call::get(url.clone());
            call.kind = Request::Delta;
            call.prefer = preferences;
            call.shortens = shortens;
            match self.call(&call).await {
                Err(GraphError::UnexpectedResponse {
                    problem: TOO_LARGE, ..
                }) if asked > 1 => size.too_large(asked),
                Err(GraphError::UnexpectedResponse {
                    problem: TOO_LARGE, ..
                }) if leaves_out && !shortens => shortens = true,
                answer => break answer?,
            }
        };
        size.fitted(self.inner.config.page_size);
        Ok((body, shortens))
    }

    async fn page_of<C>(
        &self,
        url: Url,
        prefer: &[HeaderValue],
        parse: fn(&serde_json::Value) -> Result<C, &'static str>,
        size: &PageSize,
        leaves_out: bool,
    ) -> Result<Page<C>, GraphError> {
        let (body, shortens) = self.sized(url, prefer, size, leaves_out).await?;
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
            .map(|item| {
                if shortens && is_shortened(item) {
                    parse(&serde_json::json!({ "id": item.get("id") }))
                } else {
                    parse(item)
                }
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(|problem| unexpected(status, problem))?;
        let next = match frame.next {
            RawNext::More(url) => PageNext::More(NextLink::new(self.checked_answer_link(url)?)),
            RawNext::Done(url) => PageNext::Done(DeltaLink::new(self.checked_answer_link(url)?)),
        };
        Ok(Page { changes, next })
    }

    /// A link from an answer, if the token may follow it.
    pub(crate) fn checked_answer_link(&self, url: Url) -> Result<Url, GraphError> {
        if self.inner.config.endpoint.owns(&url) {
            Ok(url)
        } else {
            Err(GraphError::ForeignLink)
        }
    }

    /// A link the caller kept, if it is under the configured Graph address: one stored for
    /// another address is unusable, and the round starts again.
    pub(crate) fn stored(&self, url: &Url) -> Result<Url, GraphError> {
        if self.inner.config.endpoint.owns(url) {
            Ok(url.clone())
        } else {
            Err(GraphError::InvalidLink)
        }
    }

    /// The address of something in the mailbox: `{base}me/{segments…}`.
    pub(crate) fn me<'a>(&self, segments: impl IntoIterator<Item = &'a str>) -> Url {
        self.inner.config.endpoint.me(segments)
    }

    /// `GET url`, its answer read whole.
    pub(crate) async fn get(
        &self,
        url: Url,
        request: Request,
        prefer: &[HeaderValue],
    ) -> Result<Body, GraphError> {
        let mut call = Call::get(url);
        call.kind = request;
        call.prefer = prefer.to_vec();
        self.call(&call).await
    }

    /// Sends a request of any kind and reads its answer whole, with the guarantees of every
    /// request: the token goes to Microsoft Graph only, a refused token is replaced once,
    /// throttling is obeyed within the mailbox's limit, and errors are typed and hold neither the
    /// address nor the body.
    ///
    /// [`GraphError::OutcomeUnknown`] comes only from a [`Repeat::Never`].
    pub(crate) async fn call(&self, call: &Call) -> Result<Body, GraphError> {
        let opened = self.open(call).await?;
        // The slot is held until the answer is read. It was done, whatever becomes of the answer;
        // only what it says can still be lost.
        let status = opened.response.status().as_u16();
        let bytes = if call.shortens {
            read_shortened(opened.response).await
        } else {
            read_body(opened.response, MAX_BODY_BYTES).await
        };
        Ok(Body {
            status,
            bytes: bytes.map_err(|error| call.failed(error))?,
        })
    }

    /// Sends a request whose answer says nothing but that it was done: once the status says so,
    /// nothing that happens to the rest of the answer matters.
    pub(crate) async fn done(&self, call: &Call) -> Result<(), GraphError> {
        self.open(call).await.map(drop)
    }

    /// `GET url` for raw content (`/$value`), handed over as it arrives.
    ///
    /// Half of the mailbox's requests at most are downloads, so that saving several large files
    /// never keeps the message the user opens next, or the sync, waiting. The time limit of a
    /// request ([`GraphConfig::request_timeout`]) is not one for the whole download, which takes
    /// as long as the file is large, but for its start and for each wait for more of it.
    pub(crate) async fn content(&self, url: Url) -> Result<Content<'_>, GraphError> {
        let Ok(download) = self.inner.downloads.acquire().await else {
            unreachable!("the downloads' semaphore is never closed")
        };
        let mut call = Call::get(url).prefer(IMMUTABLE_IDS);
        call.kind = Request::Content;
        let opened = self.open(&call).await?;
        Ok(Content {
            response: opened.response,
            longest_wait: self.inner.config.request_timeout,
            _slot: opened.slot,
            _download: download,
        })
    }

    /// Sends a request with an access token, following auth's contract for a refused token: reject
    /// it, take a new one, send once more, and report a second refusal. A refusal with a claims
    /// challenge is reported at once: no refresh can answer it.
    async fn open(&self, call: &Call) -> Result<Opened<'_>, GraphError> {
        // Every address is checked once more here: the token never leaves Microsoft Graph.
        if !self.inner.config.endpoint.owns(&call.url) {
            return Err(GraphError::ForeignLink);
        }
        let token = self.token().await?;
        match self.send(call, &token).await? {
            Answer::Opened(opened) => return Ok(opened),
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
                self.reject(&token).await;
                if call.repeat == Repeat::Checked {
                    return Err(GraphError::CheckAgain);
                }
            }
        }
        let token = self.token().await?;
        match self.send(call, &token).await? {
            Answer::Opened(opened) => Ok(opened),
            Answer::Unauthorized { error, claims } => {
                Err(GraphError::Unauthorized { error, claims })
            }
        }
    }

    /// Sends one request until it is answered: throttling and transient failures are retried by
    /// the policy, within the mailbox's limit.
    async fn send(&self, call: &Call, token: &AccessToken) -> Result<Answer<'_>, GraphError> {
        let policy = self.inner.config.retry;
        let mut retry = 0;
        loop {
            let longest_wait = match call.latest {
                Some(latest) => latest.saturating_duration_since(Instant::now()),
                None => policy.max_delay,
            };
            let slot = self
                .slots(call.weight, longest_wait)
                .await
                .map_err(|left| GraphError::MailboxPaused { retry_after: left })?;
            // The token or the slot may have taken long.
            if call.latest.is_some_and(|latest| Instant::now() > latest) {
                return Err(GraphError::CheckAgain);
            }
            let limit = if call.upload {
                self.inner.config.upload_timeout
            } else {
                self.inner.config.request_timeout
            };
            // Making the connection may take long as well, and the request leaves only after that.
            let limit = call.answer_by.map_or(limit, |moment| {
                limit.min(moment.saturating_duration_since(Instant::now()))
            });
            let request = self.request(call, token, limit);
            #[cfg(feature = "test-endpoints")]
            my_mail_auth::guard::local_only(&call.url);
            let response = match tokio::time::timeout(limit, request.send()).await {
                Ok(Ok(response)) => response,
                Ok(Err(error)) => return Err(call.failed(transport_error(error))),
                Err(_) => return Err(call.failed(GraphError::Stalled)),
            };
            let status = response.status();
            if status.is_success() {
                return Ok(Answer::Opened(Opened { response, slot }));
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
            let in_doubt = call.repeat == Repeat::Never && retry::leaves_open(status);
            if !retry::is_retryable(status) && !in_doubt {
                return Err(GraphError::from_answer(
                    error,
                    call.kind == Request::Delta,
                    retry_after,
                ));
            }
            // Never sooner than our own back-off: "0 seconds", or a date that has passed, would
            // be a loop.
            let backoff = retry::backoff(&policy, retry);
            let wait = retry_after.map_or(backoff, |asked| asked.max(backoff));
            if retry::is_throttling(status) || retry_after.is_some() {
                // Microsoft counts every request of a throttled client: hold the whole mailbox.
                self.inner.limiter.pause(wait);
            }
            let last = call.repeat == Repeat::Checked || retry >= policy.max_retries;
            if in_doubt || last || wait > policy.max_delay {
                let error =
                    GraphError::from_answer(error, call.kind == Request::Delta, retry_after);
                return Err(if in_doubt {
                    GraphError::unknown(error)
                } else {
                    error
                });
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

    /// The HTTP request of a call, `limit` to its answer.
    fn request(
        &self,
        call: &Call,
        token: &AccessToken,
        limit: Duration,
    ) -> reqwest::RequestBuilder {
        let mut builder = self
            .inner
            .http
            .request(call.method.clone(), call.url.clone())
            .bearer_auth(token.expose_secret());
        builder = if call.kind == Request::Content {
            builder.header(ACCEPT, "*/*").timeout(LONGEST_DOWNLOAD)
        } else {
            builder
                .header(ACCEPT, "application/json")
                // Microsoft lists it as required for the delta functions, even on a GET.
                .header(CONTENT_TYPE, call.media_type)
                .timeout(limit)
        };
        if call.eventual {
            builder = builder.header("ConsistencyLevel", "eventual");
        }
        for preference in &call.prefer {
            builder = builder.header("Prefer", preference.clone());
        }
        match &call.body {
            Some(body) => builder.body(body.clone()),
            // Microsoft requires `Content-Length: 0` for a POST without a body (message: send).
            None if call.method == Method::POST => builder.header(CONTENT_LENGTH, "0"),
            None => builder,
        }
    }
}

impl Call {
    /// A request that ended without a readable answer. One that must not be repeated is in doubt
    /// from the moment it may have reached Microsoft: only a connection that was never made says
    /// it did not.
    pub(crate) fn failed(&self, error: GraphError) -> GraphError {
        let never_sent = matches!(error, GraphError::Offline(_) | GraphError::Tls(_));
        if self.repeat == Repeat::Never && !never_sent {
            GraphError::unknown(error)
        } else {
            error
        }
    }
}

/// A successful answer, read whole.
pub(crate) struct Body {
    pub(crate) status: u16,
    pub(crate) bytes: Vec<u8>,
}

impl Body {
    /// The answer as JSON.
    pub(crate) fn json(&self) -> Result<serde_json::Value, GraphError> {
        serde_json::from_slice(&self.bytes)
            .map_err(|_| unexpected(self.status, "the answer is not JSON"))
    }
}

/// A successful answer whose content has not been read yet, and the mailbox's slot it takes until
/// it has.
struct Opened<'a> {
    response: reqwest::Response,
    slot: SemaphorePermit<'a>,
}

/// Raw content as it arrives. Dropping it ends the request.
pub(crate) struct Content<'a> {
    response: reqwest::Response,
    longest_wait: Duration,
    _slot: SemaphorePermit<'a>,
    _download: SemaphorePermit<'a>,
}

impl Content<'_> {
    /// How many bytes are coming, when Graph says.
    pub(crate) fn length(&self) -> Option<u64> {
        self.response.content_length()
    }

    /// The next bytes; `None` at the end.
    pub(crate) async fn next(&mut self) -> Result<Option<impl AsRef<[u8]> + use<>>, GraphError> {
        tokio::time::timeout(self.longest_wait, self.response.chunk())
            .await
            .map_err(|_| GraphError::Stalled)?
            .map_err(transport_error)
    }
}

/// What one request came back with.
enum Answer<'a> {
    Opened(Opened<'a>),
    Unauthorized {
        error: ServiceError,
        claims: Option<String>,
    },
}

pub(crate) fn unexpected(status: u16, problem: &'static str) -> GraphError {
    GraphError::UnexpectedResponse { status, problem }
}

/// A request that failed without an answer, sorted by what to do about it. The address is
/// dropped from the error first: it holds folder ids and delta tokens, and the error may be
/// logged or shown under "Details".
///
/// - No secure connection could be made, the certificate was refused ([`GraphError::Tls`]): a
///   failure to connect with one of rustls in its source chain. TLS that fails later, on a
///   connection that carried the request, is not this: the request may have arrived.
/// - No connection at all: [`GraphError::Offline`]. These two alone say that nothing was sent.
/// - Connected, but no answer in time: [`GraphError::Timeout`].
/// - The answer arrived and could not be decoded: [`GraphError::Decode`]. When its content is
///   decoded as it arrives, reqwest reports a connection that broke in the middle as a failure to
///   decode too; that one is a network error, by the failure to read underneath.
/// - Anything else (the connection broke, TLS included): [`GraphError::Network`].
pub(crate) fn transport_error(error: reqwest::Error) -> GraphError {
    let error = error.without_url();
    if error.is_connect() {
        if is_tls(&error) {
            GraphError::Tls(error)
        } else {
            GraphError::Offline(error)
        }
    } else if error.is_timeout() {
        GraphError::Timeout(error)
    } else if error.is_decode() && !broke_off(&error) {
        GraphError::Decode(error)
    } else {
        GraphError::Network(error)
    }
}

/// Whether rustls failed somewhere underneath.
fn is_tls(error: &reqwest::Error) -> bool {
    any_cause(error, <dyn std::error::Error>::is::<rustls::Error>)
}

/// Whether the connection broke while the answer's content came: hyper's error is underneath, as
/// it is not when the content arrived and its compression was at fault.
fn broke_off(error: &reqwest::Error) -> bool {
    any_cause(error, <dyn std::error::Error>::is::<hyper::Error>)
}

/// Whether `test` holds for the error or anything in its source chain. An `io::Error` hides the
/// error it wraps from `source()` (it returns that error's own source, skipping it), so the walk
/// goes through `get_ref` there; reqwest's chain for a failed handshake is two `io::Error`s deep.
fn any_cause(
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

/// Whether an answer came and could not be understood: about one item, this is a fault of that item.
pub(crate) fn makes_no_sense(error: &GraphError) -> bool {
    matches!(error, GraphError::UnexpectedResponse { status: 200, .. })
}

/// The answer's body, at most `limit` bytes.
pub(crate) async fn read_body(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, GraphError> {
    let status = response.status().as_u16();
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(transport_error)? {
        if body.len() + chunk.len() > limit {
            return Err(GraphError::UnexpectedResponse {
                status,
                problem: TOO_LARGE,
            });
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// How many items pages are asked to hold: fewer after one that was too large, and more again after some that were not.
/// Without that, one large item would make every later round one of single items.
struct PageSize {
    items: AtomicU32,
    /// Pages read since it last changed.
    fitted: AtomicU32,
}

impl PageSize {
    fn new(items: u32) -> Self {
        Self {
            items: AtomicU32::new(items),
            fitted: AtomicU32::new(0),
        }
    }

    fn now(&self) -> u32 {
        self.items.load(Ordering::Relaxed)
    }

    fn too_large(&self, asked: u32) {
        self.items.fetch_min((asked / 4).max(1), Ordering::Relaxed);
        self.fitted.store(0, Ordering::Relaxed);
    }

    /// `most` is what the configuration says.
    fn fitted(&self, most: u32) {
        let now = self.now();
        if now >= most {
            return;
        }
        if self.fitted.fetch_add(1, Ordering::Relaxed) + 1 >= PAGES_UNTIL_LARGER {
            self.fitted.store(0, Ordering::Relaxed);
            let larger = now.saturating_mul(4).min(most);
            self.items.store(larger, Ordering::Relaxed);
        }
    }
}

/// So many pages must have fitted before larger ones are asked for.
const PAGES_UNTIL_LARGER: u32 = 8;
/// The longest text kept of an answer that is shortened.
const MAX_KEPT_TEXT: usize = 4 * 1024 * 1024;
/// How much is received of such an answer; none of it is held but what stays.
const MAX_SHORTENED_BYTES: usize = 256 * 1024 * 1024;
/// What stands in the place of a text that was left out. Not a text, so that nobody can write it into one.
const LEFT_OUT: &str = "@my-mail.leftOut";

/// The answer's body without the texts longer than [`MAX_KEPT_TEXT`]; what is left is at most
/// [`MAX_BODY_BYTES`], as in every answer.
async fn read_shortened(mut response: reqwest::Response) -> Result<Vec<u8>, GraphError> {
    let too_large = GraphError::UnexpectedResponse {
        status: response.status().as_u16(),
        problem: TOO_LARGE,
    };
    let mut shortener = Shortener::new(MAX_KEPT_TEXT);
    let mut received = 0_usize;
    while let Some(chunk) = response.chunk().await.map_err(transport_error)? {
        received = received.saturating_add(chunk.len());
        shortener.add(&chunk);
        if received > MAX_SHORTENED_BYTES || shortener.kept.len() > MAX_BODY_BYTES {
            return Err(too_large);
        }
    }
    Ok(shortener.kept)
}

/// Takes the long texts out of JSON while it arrives.
struct Shortener {
    kept: Vec<u8>,
    longest: usize,
    /// Where the text begins that is being read.
    text: Option<usize>,
    is_escaped: bool,
    is_left_out: bool,
}

impl Shortener {
    fn new(longest: usize) -> Self {
        Self {
            kept: Vec::new(),
            longest,
            text: None,
            is_escaped: false,
            is_left_out: false,
        }
    }

    fn add(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            let Some(start) = self.text else {
                if byte == b'"' {
                    self.text = Some(self.kept.len());
                }
                self.kept.push(byte);
                continue;
            };
            let is_end = byte == b'"' && !self.is_escaped;
            self.is_escaped = byte == b'\\' && !self.is_escaped;
            if !self.is_left_out {
                self.kept.push(byte);
                if self.kept.len() - start > self.longest.saturating_add(2) {
                    self.kept.truncate(start);
                    self.kept
                        .extend_from_slice(format!("{{\"{LEFT_OUT}\":true}}").as_bytes());
                    self.is_left_out = true;
                }
            }
            if is_end {
                self.text = None;
                self.is_left_out = false;
            }
        }
    }
}

/// Whether a text was left out of this, wherever in it.
fn is_shortened(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Object(object) => {
            object.contains_key(LEFT_OUT) || object.values().any(is_shortened)
        }
        serde_json::Value::Array(items) => items.iter().any(is_shortened),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_texts_are_left_out_wherever_the_answer_is_cut() {
        let json =
            r#"{"a":"12345","b":["123456","\"\\\"\"\\",{"c":"123456789"}],"d":"","e":"\u00e9"}"#;
        let expected = serde_json::json!({
            "a": "12345", "b": [{LEFT_OUT: true}, {LEFT_OUT: true}, {"c": {LEFT_OUT: true}}],
            "d": "", "e": {LEFT_OUT: true}
        });
        for size in 1..json.len() {
            let mut shortener = Shortener::new(5);
            json.as_bytes()
                .chunks(size)
                .for_each(|chunk| shortener.add(chunk));
            let read: serde_json::Value = serde_json::from_slice(&shortener.kept).unwrap();
            assert_eq!(read, expected, "{size}");
            assert!(
                is_shortened(&read) && is_shortened(&read["b"][2]) && !is_shortened(&read["a"])
            );
        }
        let mut shortener = Shortener::new(100);
        shortener.add(json.as_bytes());
        assert_eq!(shortener.kept, json.as_bytes());
    }

    #[test]
    fn pages_grow_again() {
        let size = PageSize::new(100);
        for smaller in [25, 6, 1, 1] {
            size.too_large(size.now());
            assert_eq!(size.now(), smaller);
        }
        for larger in [4, 16, 64, 100, 100] {
            for _ in 0..PAGES_UNTIL_LARGER {
                size.fitted(100);
            }
            assert_eq!(size.now(), larger);
        }
    }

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

    /// A request body that fails with an error of rustls, as the connection does when TLS breaks
    /// after the handshake.
    struct TlsBreaks;

    impl hyper::body::Body for TlsBreaks {
        type Data = Bytes;
        type Error = rustls::Error;

        fn poll_frame(
            self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Option<Result<hyper::body::Frame<Bytes>, rustls::Error>>> {
            std::task::Poll::Ready(Some(Err(rustls::Error::DecryptError)))
        }
    }

    #[tokio::test]
    async fn tls_that_breaks_after_the_handshake_does_not_say_never_sent() {
        let server = wiremock::MockServer::start().await;
        my_mail_auth::guard::local_only(&server.uri().parse().unwrap());
        let error = reqwest::Client::new()
            .post(server.uri())
            .body(reqwest::Body::wrap(TlsBreaks))
            .send()
            .await
            .unwrap_err();
        assert!(any_cause(
            &error,
            <dyn std::error::Error>::is::<rustls::Error>
        ));
        let error = transport_error(error);
        assert!(matches!(error, GraphError::Network(_)), "{error:?}");
        let send = Call::post(server.uri().parse().unwrap(), Repeat::Never);
        assert!(matches!(send.failed(error), GraphError::OutcomeUnknown(_)));
    }
}
