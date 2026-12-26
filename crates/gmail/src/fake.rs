//! A fake Gmail on this computer, for the tests of this crate and of every crate above it.
//!
//! Built only with the `test-endpoints` feature. It keeps a mailbox and answers the calls my-mail
//! makes as Google's documentation describes them, Google's sign-in included, so that a test goes
//! through the real client and real connections. A call it does not know is refused with `501`, and
//! [`FakeGmail::fail`] makes any call go wrong. It enforces what Google enforces: tokens,
//! permissions, one use of a code, the limits of a batch.
//!
//! What only Google can say (`target/plans/google.md`, §6) it does as reported or as the
//! documentation suggests; a live run has to compare.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::missing_panics_doc,
    clippy::must_use_candidate,
    reason = "a tool of the tests: a wrong use of it has to end the test"
)]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::future::Future;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use base64::Engine as _;
use base64::engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD};
use bytes::Bytes;
use http_body_util::{BodyExt as _, Full};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{HeaderMap, Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use my_mail_auth::{AccessToken, RefreshToken};
use my_mail_mime::{Mime, Part};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use url::Url;

use crate::sign_in::scope::{self, GrantedScopes, Scope};
use crate::sign_in::{GoogleAccounts, GoogleClient};
use crate::{
    AccessTokens, DraftId, GmailEndpoint, HistoryId, LabelId, MessageId, SystemLabel, TokenProblem,
    TokenUnavailable,
};

/// The made-up client's id and secret.
const CLIENT_ID: &str = "100000000001-fake.apps.googleusercontent.com";
const CLIENT_SECRET: &str = "made-up-client-secret";
/// The account's `sub` and address.
const SUBJECT: &str = "100000000000000000001";
const ADDRESS: &str = "ada@example.com";
/// The first message's number: ids look like Gmail's, sixteen hexadecimal digits.
const FIRST_ID: u64 = 0x18c0_0000_0000_0000;

/// What goes wrong with a request.
#[derive(Debug, Clone)]
pub enum Fault {
    /// This answer instead, and nothing is done.
    Answer {
        /// The HTTP status.
        status: u16,
        /// Google's reason (`rateLimitExceeded`).
        reason: &'static str,
        /// The message.
        message: String,
        /// `Retry-After` in seconds.
        retry_after: Option<u64>,
    },
    /// The connection ends without an answer, and nothing was done.
    LostRequest,
    /// It is done, and the connection ends without an answer.
    LostAnswer,
    /// The connection ends without an answer, and it is done only after this time.
    Late(Duration),
    /// It is done, but slower.
    Slow(Duration),
    /// It is done, but the batch it is in has no answer to it.
    LeftOut,
    /// This body with status 200, whatever was asked.
    Body(String),
}

impl Fault {
    /// An answer with this status and reason.
    pub fn status(status: u16, reason: &'static str) -> Self {
        Self::Answer {
            status,
            reason,
            message: "made-up message about ada@example.com".to_owned(),
            retry_after: None,
        }
    }

    /// `429` with `Retry-After`.
    pub fn throttled(seconds: u64) -> Self {
        Self::Answer {
            status: 429,
            reason: "rateLimitExceeded",
            message: "Too many requests: User-rate limit exceeded".to_owned(),
            retry_after: Some(seconds),
        }
    }
}

/// Hears of every request, as `METHOD path`, and can hold it for as long as it wants. Those inside a batch are not told of. After a space
/// it is said what the path leaves out: the draft that is sent, and where an upload goes (`drafts/r-1`, or `drafts` for a new one).
pub trait Listener: Send + Sync + 'static {
    /// One has come. What goes wrong with it, if nothing else was [planned](FakeGmail::fail) before.
    fn comes<'a>(
        &'a self,
        request: &'a str,
    ) -> Pin<Box<dyn Future<Output = Option<Fault>> + Send + 'a>>;

    /// It is over, and its answer comes next, if there is one.
    fn goes<'a>(&'a self, request: &'a str) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>>;
}

/// A request the fake got. Those inside a batch follow the batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    /// `GET`, `POST` …
    pub method: String,
    /// Path and query, below `users/me/` for the calls of the API.
    pub path: String,
    /// The quota units it cost.
    pub units: u32,
}

/// A message as the fake keeps it.
#[derive(Debug, Clone)]
pub struct FakeMessage {
    /// Its id.
    pub id: MessageId,
    /// Its conversation.
    pub thread: String,
    /// Its labels.
    pub labels: BTreeSet<String>,
    /// The message itself.
    pub raw: Vec<u8>,
    history: u64,
    date: i64,
}

struct Session {
    path: String,
    query: Vec<(String, String)>,
    about: Value,
    size: usize,
    got: Vec<u8>,
    done: Option<Value>,
}

struct Grant {
    challenge: String,
    redirect: String,
    scopes: String,
}

struct State {
    base: String,
    messages: BTreeMap<String, FakeMessage>,
    labels: Vec<Value>,
    drafts: BTreeMap<String, String>,
    history: Vec<(u64, Value)>,
    now: u64,
    oldest: u64,
    born: u64,
    page: usize,
    vacation: Value,
    filters: Vec<Value>,
    attachments: HashMap<String, (String, String)>,
    /// What an upload that came too late laid into a draft.
    late: Vec<String>,
    sessions: HashMap<String, Session>,
    codes: HashMap<String, Grant>,
    access: HashMap<String, String>,
    refresh: HashMap<String, String>,
    rotates: bool,
    keeps_message_ids: bool,
    puts_together: bool,
    faults: Vec<(String, usize, Fault)>,
    /// Texts of this many bytes or more are given only when they are asked for.
    apart_from: usize,
    asked: Vec<Asked>,
    listener: Option<Arc<dyn Listener>>,
}

/// The fake. It ends when it is dropped.
pub struct FakeGmail {
    state: Arc<Mutex<State>>,
    server: JoinHandle<()>,
}

impl Drop for FakeGmail {
    fn drop(&mut self) {
        self.server.abort();
    }
}

/// The access tokens of the fake's account, without a sign-in.
pub struct FakeTokens(Arc<Mutex<State>>, Mutex<Option<String>>);

impl FakeTokens {
    fn held(&self) -> MutexGuard<'_, Option<String>> {
        self.1.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn give(&self) -> Result<AccessToken, TokenUnavailable> {
        let mut held = self.held();
        if held.is_none() {
            let mut state = lock(&self.0);
            if state.refresh.is_empty() {
                return Err(TokenUnavailable::bare(TokenProblem::SignInAgain));
            }
            let scopes = format!("{} {}", scope::GMAIL, scope::GMAIL_SETTINGS);
            *held = Some(state.new_access(&scopes));
        }
        Ok(AccessToken::new(
            held.clone().unwrap_or_default(),
            SystemTime::now() + Duration::from_hours(1),
        ))
    }
}

impl AccessTokens for FakeTokens {
    fn access_token(&self) -> impl Future<Output = Result<AccessToken, TokenUnavailable>> + Send {
        std::future::ready(self.give())
    }

    fn reject(&self, refused: &AccessToken) -> impl Future<Output = ()> + Send {
        let mut held = self.held();
        if held.as_deref() == Some(refused.expose_secret()) {
            *held = None;
        }
        std::future::ready(())
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl FakeGmail {
    /// Starts one with an empty mailbox, at a port of its own.
    pub async fn start() -> Self {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
            .await
            .unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        let labels = SystemLabel::ALL
            .iter()
            .map(|label| json!({"id": label.as_str(), "name": label.as_str(), "type": "system"}))
            .collect();
        let state = Arc::new(Mutex::new(State {
            base,
            messages: BTreeMap::new(),
            labels,
            drafts: BTreeMap::new(),
            history: Vec::new(),
            now: 1000,
            oldest: 1000,
            born: 0,
            page: 500,
            vacation: json!({"enableAutoReply": false}),
            filters: Vec::new(),
            attachments: HashMap::new(),
            late: Vec::new(),
            sessions: HashMap::new(),
            codes: HashMap::new(),
            access: HashMap::new(),
            refresh: HashMap::from([("made-up-refresh-0".to_owned(), String::new())]),
            rotates: false,
            keeps_message_ids: false,
            puts_together: false,
            faults: Vec::new(),
            apart_from: usize::MAX,
            asked: Vec::new(),
            listener: None,
        }));
        let server = tokio::spawn(serve(listener, Arc::clone(&state)));
        Self { state, server }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// Where it is, for its sign-in and its mail.
    pub fn url(&self) -> Url {
        self.state().base.parse().unwrap()
    }

    /// Its address for [`GmailConfig`](crate::GmailConfig).
    pub fn endpoint(&self) -> GmailEndpoint {
        GmailEndpoint::at(self.url()).unwrap()
    }

    /// Its addresses for a sign-in.
    pub fn accounts(&self) -> GoogleAccounts {
        GoogleAccounts::at(self.url()).unwrap()
    }

    /// The only client it knows.
    pub fn client(&self) -> GoogleClient {
        GoogleClient::pasted(CLIENT_ID, CLIENT_SECRET).unwrap()
    }

    /// Access tokens without a sign-in.
    pub fn tokens(&self) -> FakeTokens {
        FakeTokens(Arc::clone(&self.state), Mutex::new(None))
    }

    /// A refresh token as if the account had signed in before, with these permissions.
    pub fn signed_in_before(&self, scopes: &[Scope]) -> RefreshToken {
        let scopes: Vec<&str> = scopes.iter().map(Scope::as_str).collect();
        RefreshToken::new(self.state().new_refresh(&scopes.join(" ")))
    }

    /// Does what the user does in the browser: allows everything asked for. Gives the page the
    /// listener showed.
    pub async fn approve(&self, authorization_url: &Url) -> String {
        self.approve_only(authorization_url, |_| true).await
    }

    /// Allows only the permissions `allowed` says yes to.
    pub async fn approve_only(
        &self,
        authorization_url: &Url,
        allowed: impl Fn(&str) -> bool,
    ) -> String {
        let asked: HashMap<String, String> = authorization_url.query_pairs().into_owned().collect();
        assert_eq!(asked["client_id"], CLIENT_ID);
        assert_eq!(asked["response_type"], "code");
        assert_eq!(asked["code_challenge_method"], "S256");
        let scopes: Vec<&str> = asked["scope"]
            .split(' ')
            .filter(|scope| allowed(scope))
            .map(|scope| match scope {
                "email" => "https://www.googleapis.com/auth/userinfo.email",
                "profile" => "https://www.googleapis.com/auth/userinfo.profile",
                other => other,
            })
            .collect();
        let code = {
            let mut state = self.state();
            let code = format!("4/made-up-code-{}", state.next());
            state.codes.insert(
                code.clone(),
                Grant {
                    challenge: asked["code_challenge"].clone(),
                    redirect: asked["redirect_uri"].clone(),
                    scopes: scopes.join(" "),
                },
            );
            code
        };
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("state", &asked["state"])
            .append_pair("code", &code)
            .append_pair("scope", &scopes.join(" "))
            .finish();
        visit(&asked["redirect_uri"], &query).await
    }

    /// Sends the browser back with an error: `access_denied` is the user's no.
    pub async fn decline(&self, authorization_url: &Url, error: &str) -> String {
        let asked: HashMap<String, String> = authorization_url.query_pairs().into_owned().collect();
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("error", error)
            .append_pair("state", &asked["state"])
            .finish();
        visit(&asked["redirect_uri"], &query).await
    }

    /// Every access token given so far stops working.
    pub fn end_access_tokens(&self) {
        self.state().access.clear();
    }

    /// The user took the permission back: every token stops working.
    pub fn end_sign_in(&self) {
        let mut state = self.state();
        state.access.clear();
        state.refresh.clear();
    }

    /// Whether this refresh token still works.
    pub fn knows(&self, token: &RefreshToken) -> bool {
        self.state().refresh.contains_key(token.expose_secret())
    }

    /// From now on every refresh gives a new refresh token and ends the old one.
    pub fn rotate_refresh_tokens(&self) {
        self.state().rotates = true;
    }

    /// Whether a sent message keeps its `Message-ID`. At first it does not, as developers report of
    /// Gmail.
    pub fn keep_message_ids(&self, keeps: bool) {
        self.state().keeps_message_ids = keeps;
    }

    /// Whether a message that is inserted and is there already in every byte becomes no second one, and the answer names the first. Google
    /// says nothing about that.
    pub fn puts_together(&self, puts: bool) {
        self.state().puts_together = puts;
    }

    /// A message comes into the conversation of `to`.
    pub fn deliver_answer(&self, to: &MessageId, raw: &[u8], labels: &[&str]) -> MessageId {
        let labels = labels.iter().map(|&label| label.to_owned()).collect();
        let mut state = self.state();
        let thread = state.messages[to.as_str()].thread.clone();
        let id = state.add(raw.to_vec(), labels, Some(&thread), None);
        MessageId::new(&id).unwrap()
    }

    /// The date Gmail has of a message.
    pub fn date(&self, id: &MessageId, date: my_mail_model::Timestamp) {
        if let Some(message) = self.state().messages.get_mut(id.as_str()) {
            message.date = date.unix_millis();
        }
    }

    /// A list has at most so many items a page from now on.
    pub fn page_size(&self, size: usize) {
        self.state().page = size.max(1);
    }

    /// A text of so many bytes or more is not in the message, but has to be asked for like a file.
    pub fn texts_apart_from(&self, size: usize) {
        self.state().apart_from = size;
    }

    /// The next `times` requests whose `METHOD path` contains `what` go wrong. A request inside a
    /// batch counts as one of its own; the batch itself is `POST batch`.
    pub fn fail(&self, what: &str, times: usize, fault: Fault) {
        self.state().faults.push((what.to_owned(), times, fault));
    }

    /// From now on `listener` hears of the requests.
    pub fn listen(&self, listener: Arc<dyn Listener>) {
        self.state().listener = Some(listener);
    }

    /// Another device writes a draft anew. Its message, which has another id from then on; `None` when the draft is gone.
    pub fn rewrite_draft(&self, id: &DraftId, raw: &[u8]) -> Option<MessageId> {
        let mut state = self.state();
        let old = state.drafts.get(id.as_str()).cloned()?;
        let thread = state.messages.get(&old)?.thread.clone();
        let labels = BTreeSet::from(["DRAFT".to_owned()]);
        let new = state.add(raw.to_vec(), labels, Some(&thread), None);
        state.remove(&old);
        state.drafts.insert(id.as_str().to_owned(), new.clone());
        MessageId::new(&new)
    }

    /// Another device sends a draft. The message in Sent; `None` when the draft is gone.
    pub fn send_draft(&self, id: &DraftId) -> Option<MessageId> {
        let sent = self.state().send(&json!({"id": id.as_str()}));
        let sent: Value = serde_json::from_str(&sent.body).ok()?;
        MessageId::new(sent["id"].as_str()?)
    }

    /// Everything works again.
    pub fn work_again(&self) {
        self.state().faults.clear();
    }

    /// Everything asked so far.
    pub fn asked(&self) -> Vec<Asked> {
        self.state().asked.clone()
    }

    /// Forgets what was asked, and gives it.
    pub fn take_asked(&self) -> Vec<Asked> {
        std::mem::take(&mut self.state().asked)
    }

    /// The quota units spent so far.
    pub fn units(&self) -> u32 {
        self.state().asked.iter().map(|asked| asked.units).sum()
    }

    /// A message arrives with these labels.
    pub fn deliver(&self, raw: &[u8], labels: &[&str]) -> MessageId {
        let mut state = self.state();
        let labels = labels.iter().map(|label| (*label).to_owned()).collect();
        let id = state.add(raw.to_vec(), labels, None, None);
        MessageId::new(&id).unwrap()
    }

    /// A short message arrives in the inbox, unread.
    pub fn deliver_text(&self, from: &str, subject: &str, text: &str) -> MessageId {
        let number = self.state().next();
        let raw = format!(
            "From: {from}\r\nTo: {ADDRESS}\r\nSubject: {subject}\r\n\
             Date: Mon, 01 Dec 2025 10:00:{:02} +0000\r\nMessage-ID: <{number}@example.com>\r\n\
             MIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{text}\r\n",
            number % 60
        );
        self.deliver(raw.as_bytes(), &["INBOX", "UNREAD"])
    }

    /// Somebody else changes a message's labels.
    pub fn relabel(&self, id: &MessageId, add: &[&str], remove: &[&str]) {
        let own = |labels: &[&str]| labels.iter().map(|label| (*label).to_owned()).collect();
        assert!(self.state().relabel(id.as_str(), &own(add), &own(remove)));
    }

    /// Somebody else deletes a message for good, and its draft.
    pub fn delete(&self, id: &MessageId) {
        assert!(self.state().remove(id.as_str()));
    }

    /// A filter that is there already or that somebody makes elsewhere: Gmail's own `criteria` and `action`. Returns its id.
    pub fn add_filter(&self, filter: &Value) -> String {
        let mut state = self.state();
        let id = format!("filter-{}", state.next());
        let mut filter = filter.clone();
        filter["id"] = json!(id);
        state.filters.push(filter);
        id
    }

    /// Somebody deletes a filter elsewhere.
    pub fn remove_filter(&self, id: &str) {
        self.state().filters.retain(|filter| filter["id"] != id);
    }

    /// The user makes a label.
    pub fn add_label(&self, name: &str) -> LabelId {
        let mut state = self.state();
        let id = format!("Label_{}", state.next());
        state
            .labels
            .push(json!({"id": id, "name": name, "type": "user"}));
        LabelId::new(&id).unwrap()
    }

    /// The history no longer reaches back before now.
    pub fn expire_history(&self) {
        let mut state = self.state();
        state.now += 10;
        state.oldest = state.now;
        state.history.clear();
    }

    /// Where the mailbox stands.
    pub fn history_id(&self) -> HistoryId {
        HistoryId::new(self.state().now)
    }

    /// A message as it is now.
    pub fn message(&self, id: &MessageId) -> Option<FakeMessage> {
        self.state().messages.get(id.as_str()).cloned()
    }

    /// Every message, the oldest first.
    pub fn messages(&self) -> Vec<FakeMessage> {
        self.state().messages.values().cloned().collect()
    }

    /// The drafts with their messages.
    pub fn drafts(&self) -> Vec<(DraftId, MessageId)> {
        self.state()
            .drafts
            .iter()
            .map(|(id, message)| (DraftId::new(id).unwrap(), MessageId::new(message).unwrap()))
            .collect()
    }

    /// Whether this message of a draft came of a request that was [late](Fault::Late).
    pub fn came_late(&self, id: &MessageId) -> bool {
        self.state().late.iter().any(|late| late == id.as_str())
    }
}

/// `GET` at the listener of a sign-in, as the browser does it after Google's redirect.
async fn visit(redirect: &str, query: &str) -> String {
    let address = redirect.strip_prefix("http://").unwrap();
    let mut stream = TcpStream::connect(address).await.unwrap();
    let request = format!("GET /?{query} HTTP/1.1\r\nHost: {address}\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.unwrap();
    answer
}

/// An answer of the fake.
struct Reply {
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: String,
}

impl Reply {
    fn json(value: &Value) -> Self {
        Self {
            status: 200,
            headers: Vec::new(),
            body: value.to_string(),
        }
    }

    fn empty(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: String::new(),
        }
    }

    fn refused(status: u16, reason: &str, message: &str) -> Self {
        let error = json!({"error": {
            "code": status, "message": message,
            "errors": [{"domain": "global", "reason": reason, "message": message}],
        }});
        Self {
            status,
            headers: Vec::new(),
            body: error.to_string(),
        }
    }

    fn oauth(status: u16, error: &str) -> Self {
        let body =
            json!({"error": error, "error_description": "made-up text about ada@example.com"});
        Self {
            status,
            headers: Vec::new(),
            body: body.to_string(),
        }
    }

    fn not_found() -> Self {
        Self::refused(404, "notFound", "Requested entity was not found.")
    }

    fn bad(message: &str) -> Self {
        Self::refused(400, "invalidArgument", message)
    }
}

/// One request, taken apart.
struct Ask {
    method: Method,
    path: String,
    query: Vec<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
}

impl Ask {
    fn first(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn all(&self, name: &str) -> impl Iterator<Item = &str> {
        self.query
            .iter()
            .filter(move |(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn header(&self, name: &str) -> &str {
        self.headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_default()
    }

    /// `METHOD path?query`, below `users/me/`.
    fn line(&self) -> String {
        let query: String = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(&self.query)
            .finish();
        let path = self
            .path
            .trim_start_matches('/')
            .replace("gmail/v1/users/me/", "");
        let mark = if query.is_empty() { "" } else { "?" };
        format!("{} {path}{mark}{query}", self.method)
    }
}

async fn serve(listener: TcpListener, state: Arc<Mutex<State>>) {
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            return;
        };
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            let service = service_fn(move |request: Request<hyper::body::Incoming>| {
                let state = Arc::clone(&state);
                async move { answer(&state, request).await }
            });
            // A lost answer ends the connection with an error: that is what it is for.
            let _ = http1::Builder::new()
                .serve_connection(TokioIo::new(stream), service)
                .await;
        });
    }
}

async fn answer(
    state: &Arc<Mutex<State>>,
    request: Request<hyper::body::Incoming>,
) -> Result<Response<Full<Bytes>>, io::Error> {
    let lost = || io::Error::other("the fake loses the connection");
    let (head, body) = request.into_parts();
    let url = Url::parse("http://fake/")
        .and_then(|base| base.join(&head.uri.to_string()))
        .map_err(io::Error::other)?;
    let ask = Ask {
        method: head.method,
        path: head.uri.path().to_owned(),
        query: url.query_pairs().into_owned().collect(),
        headers: head.headers,
        body: body.collect().await.map_err(|_| lost())?.to_bytes(),
    };
    let listener = lock(state).listener.clone();
    let line = lock(state).line(&ask);
    let mut fault = lock(state).fault(&ask);
    if let Some(listener) = &listener {
        let planned = listener.comes(&line).await;
        fault = fault.or(planned);
    }
    let reply = done(state, ask, fault).await;
    if let Some(listener) = &listener {
        listener.goes(&line).await;
    }
    let reply = reply?;
    let mut response = Response::builder()
        .status(StatusCode::from_u16(reply.status).unwrap())
        .header("content-type", "application/json; charset=UTF-8");
    for (name, value) in reply.headers {
        response
            .headers_mut()
            .unwrap()
            .insert(name, value.parse().unwrap());
    }
    Ok(response.body(Full::new(Bytes::from(reply.body))).unwrap())
}

/// Does what is asked for, as far as `fault` lets it.
async fn done(
    state: &Arc<Mutex<State>>,
    ask: Ask,
    fault: Option<Fault>,
) -> Result<Reply, io::Error> {
    let lost = || io::Error::other("the fake loses the connection");
    Ok(match fault {
        Some(Fault::LostRequest) => return Err(lost()),
        Some(Fault::Late(wait)) => {
            let state = Arc::clone(state);
            tokio::spawn(async move {
                tokio::time::sleep(wait).await;
                let mut state = lock(&state);
                let before = state.drafts.clone();
                let _ = state.handle(&ask);
                let drafts = state.drafts.iter();
                let late = drafts.filter(|(id, message)| before.get(*id) != Some(*message));
                let late: Vec<_> = late.map(|(_, message)| message.clone()).collect();
                state.late.extend(late);
            });
            return Err(lost());
        }
        Some(Fault::LostAnswer | Fault::LeftOut) => {
            let _ = lock(state).handle(&ask);
            return Err(lost());
        }
        Some(Fault::Slow(wait)) => {
            let reply = lock(state).handle(&ask);
            tokio::time::sleep(wait).await;
            reply
        }
        Some(fault) => fault_reply(&fault),
        None => lock(state).handle(&ask),
    })
}

fn fault_reply(fault: &Fault) -> Reply {
    match fault {
        Fault::Answer {
            status,
            reason,
            message,
            retry_after,
        } => {
            let mut reply = Reply::refused(*status, reason, message);
            reply
                .headers
                .extend(retry_after.map(|seconds| ("retry-after", seconds.to_string())));
            reply
        }
        Fault::Body(body) => Reply {
            status: 200,
            headers: Vec::new(),
            body: body.clone(),
        },
        _ => Reply::empty(500),
    }
}

/// The price of a call, by <https://developers.google.com/workspace/gmail/api/reference/quota>.
fn units(ask: &Ask, segments: &[&str]) -> u32 {
    let whole = !matches!(ask.first("format"), Some("minimal" | "metadata"));
    match (ask.method.as_str(), segments) {
        ("GET", ["messages" | "drafts", _]) => {
            if whole {
                60
            } else {
                20
            }
        }
        ("GET", ["threads", _]) => {
            if whole {
                120
            } else {
                40
            }
        }
        ("GET", ["messages", _, "attachments", _]) | ("POST", ["messages", _, "trash"]) => 20,
        ("POST", ["messages", "batchModify"]) => 50,
        ("POST", ["messages"] | ["messages", "import"]) => 25,
        ("POST", ["drafts", "send"]) => 100,
        ("POST", ["drafts"]) | ("DELETE", ["drafts", _]) => 10,
        ("PUT", ["drafts", _]) => 15,
        ("GET", ["messages" | "drafts"]) => 5,
        ("GET", ["history"]) => 2,
        ("GET", _) => 1,
        _ => 5,
    }
}

impl State {
    fn next(&mut self) -> u64 {
        self.born += 1;
        self.born
    }

    fn new_access(&mut self, scopes: &str) -> String {
        let token = format!("made-up-access-{}", self.next());
        self.access.insert(token.clone(), scopes.to_owned());
        token
    }

    fn new_refresh(&mut self, scopes: &str) -> String {
        let token = format!("made-up-refresh-{}", self.next());
        self.refresh.insert(token.clone(), scopes.to_owned());
        token
    }

    fn fault(&mut self, ask: &Ask) -> Option<Fault> {
        let line = ask.line();
        let at = self
            .faults
            .iter()
            .position(|(what, times, _)| *times > 0 && line.contains(what.as_str()))?;
        let (_, times, fault) = &mut self.faults[at];
        *times -= 1;
        Some(fault.clone())
    }

    fn record(&mut self, events: Value) -> u64 {
        self.now += 7;
        self.history.push((self.now, events));
        self.now
    }

    fn event(&self, id: &str) -> Value {
        let thread = self.messages.get(id).map_or(id, |message| &message.thread);
        json!({"id": id, "threadId": thread})
    }

    fn add(
        &mut self,
        raw: Vec<u8>,
        labels: BTreeSet<String>,
        thread: Option<&str>,
        date: Option<i64>,
    ) -> String {
        let id = format!("{:016x}", FIRST_ID + self.next());
        let date = date.unwrap_or_else(|| {
            let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
            i64::try_from(now.unwrap().as_millis()).unwrap()
        });
        let thread = thread.unwrap_or(&id).to_owned();
        self.messages.insert(
            id.clone(),
            FakeMessage {
                id: MessageId::new(&id).unwrap(),
                thread,
                labels,
                raw,
                history: 0,
                date,
            },
        );
        let event = self.event(&id);
        let now = self.record(json!({"messagesAdded": [{"message": event}]}));
        if let Some(message) = self.messages.get_mut(&id) {
            message.history = now;
        }
        id
    }

    fn remove(&mut self, id: &str) -> bool {
        let event = self.event(id);
        if self.messages.remove(id).is_none() {
            return false;
        }
        self.drafts.retain(|_, message| message != id);
        self.record(json!({"messagesDeleted": [{"message": event}]}));
        true
    }

    fn relabel(&mut self, id: &str, add: &BTreeSet<String>, remove: &BTreeSet<String>) -> bool {
        let event = self.event(id);
        let Some(message) = self.messages.get_mut(id) else {
            return false;
        };
        let added: Vec<&String> = add.difference(&message.labels).collect();
        let removed: Vec<&String> = remove.intersection(&message.labels).collect();
        let mut events = json!({});
        if !added.is_empty() {
            events["labelsAdded"] = json!([{"message": event, "labelIds": added}]);
        }
        if !removed.is_empty() {
            events["labelsRemoved"] = json!([{"message": event, "labelIds": removed}]);
        }
        if events == json!({}) {
            return true;
        }
        message.labels = message
            .labels
            .union(add)
            .filter(|label| !remove.contains(*label))
            .cloned()
            .collect();
        let now = self.record(events);
        if let Some(message) = self.messages.get_mut(id) {
            message.history = now;
        }
        true
    }

    fn handle(&mut self, ask: &Ask) -> Reply {
        let path = ask.path.trim_start_matches('/').to_owned();
        let segments: Vec<String> = path.split('/').map(percent_decoded).collect();
        let segments: Vec<&str> = segments.iter().map(String::as_str).collect();
        match (ask.method.as_str(), segments.as_slice()) {
            ("POST", ["token"]) => self.token(ask),
            ("POST", ["revoke"]) => self.revoke(ask),
            ("POST", ["batch", "gmail", "v1"]) => self.batch(ask),
            ("PUT", ["upload", "gmail", "v1", "sessions", id]) => self.upload_piece(ask, id),
            ("POST" | "PUT", ["upload", "gmail", "v1", "users", "me", rest @ ..]) => {
                self.begin_upload(ask, rest)
            }
            (_, ["gmail", "v1", "users", "me", rest @ ..]) => self.call(ask, rest),
            _ => Reply::refused(501, "notImplemented", "the fake does not know this"),
        }
    }

    /// The permissions of the request's access token.
    fn authorized(&self, ask: &Ask) -> Result<GrantedScopes, Reply> {
        ask.header("authorization")
            .strip_prefix("Bearer ")
            .and_then(|token| self.access.get(token))
            .map(|scopes| GrantedScopes::new(scopes))
            .filter(|scopes| scopes.has(scope::GMAIL))
            .ok_or_else(|| Reply::refused(401, "authError", "Invalid Credentials"))
    }

    fn token(&mut self, ask: &Ask) -> Reply {
        let form: HashMap<String, String> = url::form_urlencoded::parse(&ask.body)
            .into_owned()
            .collect();
        let of = |name: &str| form.get(name).map_or("", String::as_str);
        self.asked.push(Asked {
            method: "POST".to_owned(),
            path: format!("token {}", of("grant_type")),
            units: 0,
        });
        if of("client_id") != CLIENT_ID || of("client_secret") != CLIENT_SECRET {
            return Reply::oauth(401, "invalid_client");
        }
        let (scopes, refresh) = match of("grant_type") {
            "authorization_code" => {
                let Some(grant) = self.codes.remove(of("code")) else {
                    return Reply::oauth(400, "invalid_grant");
                };
                let challenge =
                    URL_SAFE_NO_PAD.encode(Sha256::digest(of("code_verifier").as_bytes()));
                if challenge != grant.challenge || of("redirect_uri") != grant.redirect {
                    return Reply::oauth(400, "invalid_grant");
                }
                let refresh = self.new_refresh(&grant.scopes);
                (grant.scopes, Some(refresh))
            }
            "refresh_token" => {
                let Some(scopes) = self.refresh.get(of("refresh_token")).cloned() else {
                    return Reply::oauth(400, "invalid_grant");
                };
                let refresh = self.rotates.then(|| {
                    self.refresh.remove(of("refresh_token"));
                    self.new_refresh(&scopes)
                });
                (scopes, refresh)
            }
            _ => return Reply::oauth(400, "unsupported_grant_type"),
        };
        let claims = json!({
            "iss": "https://accounts.google.com", "aud": CLIENT_ID, "azp": CLIENT_ID,
            "sub": SUBJECT, "email": ADDRESS, "email_verified": true, "name": "Ada Example",
        });
        let mut answer = json!({
            "access_token": self.new_access(&scopes), "expires_in": 3599, "token_type": "Bearer",
            "scope": scopes,
        });
        if scopes.split(' ').any(|scope| scope == "openid") {
            let claims = URL_SAFE_NO_PAD.encode(claims.to_string());
            answer["id_token"] = format!("e30.{claims}.bWFkZS11cA").into();
        }
        if let Some(refresh) = refresh {
            answer["refresh_token"] = refresh.into();
        }
        Reply::json(&answer)
    }

    fn revoke(&mut self, ask: &Ask) -> Reply {
        let token = url::form_urlencoded::parse(&ask.body)
            .find(|(name, _)| name == "token")
            .map(|(_, token)| token.into_owned())
            .unwrap_or_default();
        if !self.refresh.contains_key(&token) && !self.access.contains_key(&token) {
            return Reply::oauth(400, "invalid_token");
        }
        self.refresh.clear();
        self.access.clear();
        Reply::json(&json!({}))
    }

    fn batch(&mut self, ask: &Ask) -> Reply {
        self.asked.push(Asked {
            method: "POST".to_owned(),
            path: "batch".to_owned(),
            units: 0,
        });
        if let Err(refused) = self.authorized(ask) {
            return refused;
        }
        let Some((_, boundary)) = ask.header("content-type").split_once("boundary=") else {
            return Reply::bad("no boundary");
        };
        let body = String::from_utf8_lossy(&ask.body).into_owned();
        let mark = format!("--{boundary}");
        let parts: Vec<&str> = body.split(mark.as_str()).skip(1).collect();
        let Some(("--\r\n", parts)) = parts.split_last().map(|(last, parts)| (*last, parts)) else {
            return Reply::bad("the batch does not end");
        };
        if parts.is_empty() || parts.len() > 100 {
            return Reply::bad("a batch has 1 to 100 requests");
        }
        let mut answers = Vec::new();
        for part in parts {
            let (outer, inner) = part.split_once("\r\n\r\n").unwrap();
            let id = outer
                .lines()
                .find_map(|line| line.strip_prefix("Content-ID: <"))
                .and_then(|id| id.strip_suffix('>'))
                .unwrap();
            let (head, body) = inner.split_once("\r\n\r\n").unwrap_or((inner, ""));
            let mut line = head.lines().next().unwrap().split(' ');
            let method: Method = line.next().unwrap().parse().unwrap();
            let url = Url::parse("http://fake/")
                .and_then(|base| base.join(line.next().unwrap()))
                .unwrap();
            let single = Ask {
                method,
                path: url.path().to_owned(),
                query: url.query_pairs().into_owned().collect(),
                headers: ask.headers.clone(),
                body: Bytes::from(body.trim_end().to_owned()),
            };
            let reply = match self.fault(&single) {
                Some(Fault::LeftOut) => continue,
                Some(Fault::Slow(_)) | None => self.handle(&single),
                Some(fault) => fault_reply(&fault),
            };
            answers.push((id.to_owned(), reply));
        }
        // "The server may perform your calls in any order."
        answers.reverse();
        let mut out = String::new();
        for (id, reply) in answers {
            let mut headers = String::new();
            for (name, value) in &reply.headers {
                let _ = write!(headers, "{name}: {value}\r\n");
            }
            let _ = write!(
                out,
                "--batch_fake\r\nContent-Type: application/http\r\nContent-ID: <response-{id}>\r\n\r\n\
                 HTTP/1.1 {} Status\r\nContent-Type: application/json; charset=UTF-8\r\n{headers}\
                 Content-Length: {}\r\n\r\n{}\r\n",
                reply.status,
                reply.body.len(),
                reply.body
            );
        }
        out.push_str("--batch_fake--\r\n");
        Reply {
            status: 200,
            headers: vec![(
                "content-type",
                "multipart/mixed; boundary=batch_fake".to_owned(),
            )],
            body: out,
        }
    }

    /// What a listener hears of a request.
    fn line(&self, ask: &Ask) -> String {
        let line = format!("{} {}", ask.method, ask.path);
        let about = if ask.path.ends_with("/drafts/send") {
            ask.json()["id"].as_str().map(str::to_owned)
        } else if let Some((_, id)) = ask.path.split_once("/sessions/") {
            self.sessions.get(id).map(|session| session.path.clone())
        } else {
            None
        };
        match about {
            Some(about) => format!("{line} {about}"),
            None => line,
        }
    }

    fn begin_upload(&mut self, ask: &Ask, rest: &[&str]) -> Reply {
        if let Err(refused) = self.authorized(ask) {
            return refused;
        }
        self.asked.push(Asked {
            method: ask.method.to_string(),
            path: format!("upload/{}", rest.join("/")),
            units: units(ask, rest),
        });
        if ask.first("uploadType") != Some("resumable")
            || ask.header("x-upload-content-type") != "message/rfc822"
        {
            return Reply::bad("only resumable uploads of messages");
        }
        if let ["drafts", id] = rest
            && !self.drafts.contains_key(*id)
        {
            return Reply::not_found();
        }
        let Ok(size) = ask.header("x-upload-content-length").parse() else {
            return Reply::bad("no size");
        };
        let id = format!("made-up-session-{}", self.next());
        self.sessions.insert(
            id.clone(),
            Session {
                path: rest.join("/"),
                query: ask.query.clone(),
                about: ask.json(),
                size,
                got: Vec::new(),
                done: None,
            },
        );
        let mut reply = Reply::empty(200);
        reply.headers.push((
            "location",
            format!("{}upload/gmail/v1/sessions/{id}?upload_id=x", self.base),
        ));
        reply
    }

    fn upload_piece(&mut self, ask: &Ask, id: &str) -> Reply {
        assert_eq!(
            ask.header("authorization"),
            "",
            "a session's address got an access token"
        );
        self.asked.push(Asked {
            method: "PUT".to_owned(),
            path: format!("session {}", ask.header("content-range")),
            units: 0,
        });
        let Some(session) = self.sessions.get_mut(id) else {
            return Reply::not_found();
        };
        if let Some(done) = &session.done {
            return Reply::json(done);
        }
        let range = ask.header("content-range").strip_prefix("bytes ").unwrap();
        let (range, total) = range.split_once('/').unwrap();
        assert_eq!(total, session.size.to_string());
        if let Some((start, end)) = range.split_once('-') {
            let (start, end): (usize, usize) = (start.parse().unwrap(), end.parse().unwrap());
            assert_eq!(end + 1 - start, ask.body.len());
            assert!(ask.body.len().is_multiple_of(256 * 1024) || end + 1 == session.size);
            if start != session.got.len() {
                return Reply::bad("the piece does not follow the last one");
            }
            session.got.extend_from_slice(&ask.body);
        }
        if session.got.len() < session.size {
            let mut reply = Reply::empty(308);
            if !session.got.is_empty() {
                reply
                    .headers
                    .push(("range", format!("bytes=0-{}", session.got.len() - 1)));
            }
            return reply;
        }
        let raw = std::mem::take(&mut session.got);
        let (path, about, query) = (
            session.path.clone(),
            session.about.clone(),
            session.query.clone(),
        );
        if self.is_draft_gone(&path) {
            return Reply::not_found();
        }
        let done = self.uploaded(&path, &about, &query, raw);
        if let Some(session) = self.sessions.get_mut(id) {
            session.done = Some(done.clone());
        }
        Reply::json(&done)
    }

    /// Whether this writes over a draft that was sent or deleted, also while the upload was under way.
    fn is_draft_gone(&self, path: &str) -> bool {
        let id = path.strip_prefix("drafts/");
        id.is_some_and(|id| !self.drafts.contains_key(id))
    }

    fn uploaded(
        &mut self,
        path: &str,
        about: &Value,
        query: &[(String, String)],
        raw: Vec<u8>,
    ) -> Value {
        let draft = BTreeSet::from(["DRAFT".to_owned()]);
        if path == "drafts" {
            let thread = about["message"]["threadId"].as_str();
            let message = self.add(raw, draft, thread, None);
            let id = format!("r-{}", self.next());
            self.drafts.insert(id.clone(), message.clone());
            return self.draft_json(&id, &message);
        }
        if let Some(id) = path.strip_prefix("drafts/") {
            let old = self.drafts.get(id).cloned().unwrap_or_default();
            let thread = self.event(&old)["threadId"].as_str().map(str::to_owned);
            let message = self.add(raw, draft, thread.as_deref(), None);
            self.drafts.insert(id.to_owned(), message.clone());
            self.remove(&old);
            return self.draft_json(id, &message);
        }
        let labels = strings(&about["labelIds"]);
        let date = query
            .iter()
            .any(|(name, value)| name == "internalDateSource" && value == "dateHeader")
            .then(|| Mime::read(raw.clone()).ok()?.message().date())
            .flatten()
            .map(my_mail_model::Timestamp::unix_millis);
        let twin = self.messages.values().find(|one| one.raw == raw);
        let twin = twin.map(|one| one.id.as_str().to_owned());
        let id = if let Some(twin) = twin.filter(|_| self.puts_together) {
            self.relabel(&twin, &labels, &BTreeSet::from(["TRASH".to_owned()]));
            twin
        } else {
            self.add(raw, labels, about["threadId"].as_str(), date)
        };
        self.message_json(&id, "minimal", &[]).unwrap_or_default()
    }

    fn draft_json(&self, id: &str, message: &str) -> Value {
        let mut value = self.event(message);
        value["labelIds"] = json!(["DRAFT"]);
        json!({"id": id, "message": value})
    }

    #[allow(clippy::too_many_lines, reason = "one line for each of Gmail's calls")]
    fn call(&mut self, ask: &Ask, rest: &[&str]) -> Reply {
        let scopes = match self.authorized(ask) {
            Ok(scopes) => scopes,
            Err(refused) => return refused,
        };
        self.asked.push(Asked {
            method: ask.method.to_string(),
            path: ask.line().split_once(' ').unwrap().1.to_owned(),
            units: units(ask, rest),
        });
        if rest.first() == Some(&"settings")
            && ask.method != Method::GET
            && !scopes.has(scope::GMAIL_SETTINGS)
        {
            return Reply::refused(
                403,
                "insufficientPermissions",
                "Request had insufficient authentication scopes.",
            );
        }
        match (ask.method.as_str(), rest) {
            ("GET", ["profile"]) => Reply::json(&json!({
                "emailAddress": ADDRESS, "messagesTotal": self.messages.len(),
                "threadsTotal": self.messages.values().map(|m| &m.thread).collect::<BTreeSet<_>>().len(),
                "historyId": self.now.to_string(),
            })),
            ("GET", ["labels"]) => Reply::json(&json!({"labels": self.labels})),
            ("POST", ["labels"]) => self.new_label(&ask.json()),
            ("GET", ["labels", id]) => self.label(id),
            ("PATCH", ["labels", id]) => self.edit_label(id, &ask.json()),
            ("DELETE", ["labels", id]) => self.delete_label(id),
            ("GET", ["messages"]) => self.list(ask),
            ("GET", ["messages", id]) => {
                let wanted: Vec<&str> = ask.all("metadataHeaders").collect();
                self.message_json(id, ask.first("format").unwrap_or("full"), &wanted)
                    .map_or_else(Reply::not_found, |value| Reply::json(&value))
            }
            ("GET", ["messages", message, "attachments", id]) => self.attachment(message, id),
            ("POST", ["messages", "batchModify"]) => {
                let body = ask.json();
                let ids = strings(&body["ids"]);
                if ids.is_empty() || ids.len() > 1000 {
                    return Reply::bad("1 to 1000 ids");
                }
                if ids.iter().any(|id| !self.messages.contains_key(id)) {
                    return Reply::bad("Invalid ids value");
                }
                for id in ids {
                    let reply = self.modify(&id, &body);
                    if reply.status != 200 {
                        return reply;
                    }
                }
                Reply::empty(204)
            }
            ("POST", ["messages", id, "modify"]) => self.modify(id, &ask.json()),
            ("POST", ["messages", id, "trash"]) => {
                self.modify_free(id, &["TRASH"], &["INBOX", "SPAM"])
            }
            ("POST", ["messages", id, "untrash"]) => self.modify_free(id, &[], &["TRASH"]),
            ("GET", ["threads", id]) => {
                let wanted: Vec<&str> = ask.all("metadataHeaders").collect();
                let format = ask.first("format").unwrap_or("full");
                let ids: Vec<String> = self
                    .messages
                    .values()
                    .filter(|message| message.thread == *id)
                    .map(|message| message.id.as_str().to_owned())
                    .collect();
                if ids.is_empty() {
                    return Reply::not_found();
                }
                let messages: Vec<Value> = ids
                    .iter()
                    .filter_map(|id| self.message_json(id, format, &wanted))
                    .collect();
                Reply::json(&json!({
                    "id": id, "historyId": self.now.to_string(), "messages": messages
                }))
            }
            ("GET", ["history"]) => self.changes(ask),
            ("GET", ["drafts"]) => {
                let drafts: Vec<Value> = self
                    .drafts
                    .iter()
                    .map(|(id, message)| json!({"id": id, "message": self.event(message)}))
                    .collect();
                self.paged(ask, "drafts", &drafts)
            }
            ("GET", ["drafts", id]) => match self.drafts.get(*id) {
                Some(message) => Reply::json(&self.draft_json(id, message)),
                None => Reply::not_found(),
            },
            ("DELETE", ["drafts", id]) => match self.drafts.get(*id).cloned() {
                Some(message) => {
                    self.remove(&message);
                    Reply::empty(204)
                }
                None => Reply::not_found(),
            },
            ("POST", ["drafts", "send"]) => self.send(&ask.json()),
            ("GET", ["settings", "vacation"]) => Reply::json(&self.vacation),
            ("PUT", ["settings", "vacation"]) => {
                self.vacation = ask.json();
                Reply::json(&self.vacation)
            }
            ("GET", ["settings", "filters"]) => {
                if self.filters.is_empty() {
                    return Reply::json(&json!({}));
                }
                Reply::json(&json!({"filter": self.filters}))
            }
            ("POST", ["settings", "filters"]) => {
                let mut filter = ask.json();
                filter["id"] = format!("filter-{}", self.next()).into();
                self.filters.push(filter.clone());
                Reply::json(&filter)
            }
            ("DELETE", ["settings", "filters", id]) => {
                let before = self.filters.len();
                self.filters.retain(|filter| filter["id"] != *id);
                if self.filters.len() == before {
                    Reply::not_found()
                } else {
                    Reply::empty(204)
                }
            }
            ("GET", ["settings", "sendAs"]) => Reply::json(&json!({"sendAs": [
                {"sendAsEmail": ADDRESS, "displayName": "Ada Example", "replyToAddress": "",
                 "signature": "<div>Ada</div>", "isPrimary": true, "isDefault": true},
                {"sendAsEmail": "team@example.com", "displayName": "Team", "replyToAddress": "",
                 "signature": "", "treatAsAlias": true, "verificationStatus": "pending"},
            ]})),
            _ => Reply::refused(501, "notImplemented", "the fake does not know this"),
        }
    }

    fn new_label(&mut self, body: &Value) -> Reply {
        let Some(name) = body["name"].as_str() else {
            return Reply::bad("Invalid label name");
        };
        if SystemLabel::ALL.iter().any(|label| label.as_str() == name) {
            return Reply::bad("Invalid label name");
        }
        if self.labels.iter().any(|label| label["name"] == name) {
            return Reply::refused(409, "aborted", "Label name exists or conflicts");
        }
        let mut label = body.clone();
        label["id"] = format!("Label_{}", self.next()).into();
        label["type"] = "user".into();
        self.labels.push(label.clone());
        Reply::json(&label)
    }

    fn label(&self, id: &str) -> Reply {
        let Some(label) = self.labels.iter().find(|label| label["id"] == id) else {
            return Reply::not_found();
        };
        let mut label = label.clone();
        let with: Vec<&FakeMessage> = self
            .messages
            .values()
            .filter(|message| message.labels.contains(id))
            .collect();
        let unread = |message: &&&FakeMessage| message.labels.contains("UNREAD");
        let threads = |messages: Vec<&&FakeMessage>| {
            let threads: BTreeSet<&str> = messages.iter().map(|m| m.thread.as_str()).collect();
            threads.len()
        };
        label["messagesTotal"] = with.len().into();
        label["messagesUnread"] = with.iter().filter(unread).count().into();
        label["threadsTotal"] = threads(with.iter().collect()).into();
        label["threadsUnread"] = threads(with.iter().filter(unread).collect()).into();
        Reply::json(&label)
    }

    fn edit_label(&mut self, id: &str, body: &Value) -> Reply {
        let label = self
            .labels
            .iter_mut()
            .find(|label| label["id"] == id && label["type"] == "user");
        let (Some(label), Some(body)) = (label, body.as_object()) else {
            return Reply::not_found();
        };
        for (field, value) in body {
            label[field] = value.clone();
        }
        Reply::json(label)
    }

    fn delete_label(&mut self, id: &str) -> Reply {
        let before = self.labels.len();
        self.labels
            .retain(|label| label["id"] != id || label["type"] != "user");
        if self.labels.len() == before {
            return Reply::not_found();
        }
        let gone = BTreeSet::from([id.to_owned()]);
        let ids: Vec<String> = self.messages.keys().cloned().collect();
        for message in ids {
            self.relabel(&message, &BTreeSet::new(), &gone);
        }
        Reply::empty(204)
    }

    fn modify(&mut self, id: &str, body: &Value) -> Reply {
        let (add, remove) = (
            strings(&body["addLabelIds"]),
            strings(&body["removeLabelIds"]),
        );
        let known = |label: &String| self.labels.iter().any(|known| known["id"] == **label);
        let bad = |label: &String| !known(label) || label == "SENT" || label == "DRAFT";
        if add.iter().chain(&remove).any(bad) {
            return Reply::bad("Invalid label");
        }
        if !self.relabel(id, &add, &remove) {
            return Reply::not_found();
        }
        self.message_json(id, "minimal", &[])
            .map_or_else(Reply::not_found, |value| Reply::json(&value))
    }

    fn modify_free(&mut self, id: &str, add: &[&str], remove: &[&str]) -> Reply {
        let own = |labels: &[&str]| labels.iter().map(|label| (*label).to_owned()).collect();
        if !self.relabel(id, &own(add), &own(remove)) {
            return Reply::not_found();
        }
        self.message_json(id, "minimal", &[])
            .map_or_else(Reply::not_found, |value| Reply::json(&value))
    }

    fn send(&mut self, body: &Value) -> Reply {
        let id = body["id"].as_str().unwrap_or_default();
        let Some(old) = self.drafts.remove(id) else {
            return Reply::not_found();
        };
        let Some(message) = self.messages.get(&old).cloned() else {
            return Reply::not_found();
        };
        let raw = if self.keeps_message_ids {
            message.raw
        } else {
            let new = format!("<made-up-{}@mail.example.com>", self.next());
            with_message_id(&message.raw, &new)
        };
        let sent = self.add(
            raw,
            BTreeSet::from(["SENT".to_owned()]),
            Some(&message.thread),
            None,
        );
        self.remove(&old);
        let mut answer = self.event(&sent);
        answer["labelIds"] = json!(["SENT"]);
        Reply::json(&answer)
    }

    /// The page of `items` a request asks for.
    fn paged(&self, ask: &Ask, name: &str, items: &[Value]) -> Reply {
        let start: usize = match ask.first("pageToken") {
            None => 0,
            Some(token) => match token.strip_prefix("page-").and_then(|at| at.parse().ok()) {
                Some(start) => start,
                None => return Reply::bad("Invalid pageToken"),
            },
        };
        let asked = ask
            .first("maxResults")
            .and_then(|most| most.parse().ok())
            .unwrap_or(100);
        let end = items.len().min(start + self.page.min(asked).min(500));
        let mut answer = json!({"resultSizeEstimate": items.len()});
        // An empty list is left out, as Google does.
        if start < end {
            answer[name] = items[start..end].into();
        }
        if end < items.len() {
            answer["nextPageToken"] = format!("page-{end}").into();
        }
        Reply::json(&answer)
    }

    fn list(&self, ask: &Ask) -> Reply {
        let labels: Vec<&str> = ask.all("labelIds").collect();
        let everything = ask.first("includeSpamTrash") == Some("true");
        let words = search_words(ask.first("q").unwrap_or_default());
        let mut found: Vec<&FakeMessage> = Vec::new();
        for message in self.messages.values() {
            let hidden = message.labels.contains("SPAM") || message.labels.contains("TRASH");
            if (hidden && !everything)
                || labels.iter().any(|label| !message.labels.contains(*label))
            {
                continue;
            }
            let mut fits = true;
            for word in &words {
                match matches(message, word) {
                    Some(matches) => fits &= matches,
                    None => return Reply::refused(501, "notImplemented", "an unknown search"),
                }
            }
            if fits {
                found.push(message);
            }
        }
        found.sort_by_key(|message| std::cmp::Reverse((message.date, message.id.clone())));
        let items: Vec<Value> = found
            .iter()
            .map(|message| json!({"id": message.id.as_str(), "threadId": message.thread}))
            .collect();
        self.paged(ask, "messages", &items)
    }

    fn changes(&self, ask: &Ask) -> Reply {
        let Some(since) = ask
            .first("startHistoryId")
            .and_then(|since| since.parse::<u64>().ok())
        else {
            return Reply::bad("Invalid startHistoryId");
        };
        if since < self.oldest {
            return Reply::not_found();
        }
        let records: Vec<Value> = self
            .history
            .iter()
            .filter(|(id, _)| *id > since)
            .map(|(id, events)| {
                let mut record = events.clone();
                record["id"] = id.to_string().into();
                record
            })
            .collect();
        let mut reply = self.paged(ask, "history", &records);
        if reply.status == 200 {
            let mut answer: Value = serde_json::from_str(&reply.body).unwrap();
            answer.as_object_mut().unwrap().remove("resultSizeEstimate");
            answer["historyId"] = self.now.to_string().into();
            reply.body = answer.to_string();
        }
        reply
    }

    fn attachment(&self, message: &str, id: &str) -> Reply {
        let Some((_, path)) = self
            .attachments
            .get(id)
            .filter(|(owner, _)| owner == message)
        else {
            return Reply::refused(400, "invalidArgument", "Invalid attachment token");
        };
        let Some(message) = self.messages.get(message) else {
            return Reply::not_found();
        };
        let mime = Mime::read(message.raw.clone()).unwrap();
        let part = mime.parts().find(|part| part_id(part) == *path).unwrap();
        let data = part.decode();
        Reply::json(&json!({"size": data.len(), "data": URL_SAFE.encode(data)}))
    }

    fn message_json(&mut self, id: &str, format: &str, wanted: &[&str]) -> Option<Value> {
        let message = self.messages.get(id)?.clone();
        let mime = Mime::read(message.raw.clone()).unwrap();
        let text = mime
            .parts()
            .find_map(|part| part.text())
            .map(|text| text.text)
            .unwrap_or_default();
        let snippet: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let snippet: String = snippet.chars().take(200).collect();
        let mut value = json!({
            "id": id, "threadId": message.thread, "labelIds": message.labels,
            "snippet": snippet.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('\'', "&#39;"),
            "historyId": message.history.to_string(), "internalDate": message.date.to_string(),
            "sizeEstimate": message.raw.len(),
        });
        let root = mime.message().root();
        match format {
            "minimal" => {}
            "raw" => value["raw"] = URL_SAFE.encode(&message.raw).into(),
            "metadata" => {
                let headers: Vec<Value> = headers(&root)
                    .into_iter()
                    .filter(|field| {
                        let name = field["name"].as_str().unwrap_or_default();
                        wanted.is_empty() || wanted.iter().any(|w| w.eq_ignore_ascii_case(name))
                    })
                    .collect();
                value["payload"] =
                    json!({"mimeType": root.media_type().as_str(), "headers": headers});
            }
            _ => value["payload"] = self.part_json(id, &root),
        }
        Some(value)
    }

    fn part_json(&mut self, message: &str, part: &Part<'_>) -> Value {
        let kind = part.media_type();
        let children: Vec<Part<'_>> = part.children().collect();
        let name = has_name(part).then(|| part.file_name().as_str().to_owned());
        let mut body = json!({"size": 0});
        if children.is_empty() {
            let data = part.decode();
            body = json!({"size": data.len()});
            if name.is_some() || kind.main_type() != "text" || data.len() >= self.apart_from {
                // Another one with every answer, as developers report.
                let id = format!("ANGjdJ-made-up-{}", self.next());
                self.attachments
                    .insert(id.clone(), (message.to_owned(), part_id(part)));
                body["attachmentId"] = id.into();
            } else {
                body["data"] = URL_SAFE.encode(data).into();
            }
        }
        let mut value = json!({
            "partId": part_id(part), "mimeType": kind.as_str(), "filename": name.unwrap_or_default(),
            "headers": headers(part), "body": body,
        });
        if !children.is_empty() {
            let parts: Vec<Value> = children
                .iter()
                .map(|child| self.part_json(message, child))
                .collect();
            value["parts"] = parts.into();
        }
        value
    }
}

fn has_name(part: &Part<'_>) -> bool {
    part.parameter("name").is_some()
        || String::from_utf8_lossy(part.raw_header())
            .to_ascii_lowercase()
            .contains("filename")
}

fn part_id(part: &Part<'_>) -> String {
    part.path().map(ToString::to_string).unwrap_or_default()
}

/// The header fields of a part, their folding undone.
fn headers(part: &Part<'_>) -> Vec<Value> {
    let text = String::from_utf8_lossy(part.raw_header()).into_owned();
    let unfolded = text.replace("\r\n ", " ").replace("\r\n\t", " ");
    unfolded
        .lines()
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| json!({"name": name, "value": value.trim()}))
        .collect()
}

/// The words of a search: what is in quotes or in braces is one.
fn search_words(search: &str) -> Vec<&str> {
    let (mut quoted, mut depth) = (false, 0);
    search
        .split(|letter: char| {
            match letter {
                '"' => quoted = !quoted,
                '{' if !quoted => depth += 1,
                '}' if !quoted => depth -= 1,
                _ => {}
            }
            letter == ' ' && !quoted && depth == 0
        })
        .filter(|word| !word.is_empty())
        .collect()
}

/// Whether a message fits one word of a search; `None` for a word the fake does not know.
fn matches(message: &FakeMessage, word: &str) -> Option<bool> {
    if let Some(word) = word.strip_prefix('-') {
        return matches(message, word).map(|fits| !fits);
    }
    if let Some(any) = word.strip_prefix('{').and_then(|any| any.strip_suffix('}')) {
        let each = search_words(any)
            .into_iter()
            .map(|word| matches(message, word));
        return each
            .collect::<Option<Vec<bool>>>()
            .map(|each| each.contains(&true));
    }
    // What is in quotes is text, also when it looks like an operator.
    let is_text = word.starts_with('"');
    let word = word.replace('"', "");
    let mime = Mime::read(message.raw.clone()).ok()?;
    let seconds = message.date / 1000;
    let header = |name: &str| {
        mime.message()
            .header(name)
            .unwrap_or_default()
            .to_lowercase()
    };
    Some(match word.split_once(':').filter(|_| !is_text) {
        Some(("after", moment)) => seconds > moment.parse().ok()?,
        Some(("before", moment)) => seconds < moment.parse().ok()?,
        Some(("has", "attachment")) => mime.parts().any(|part| has_name(&part)),
        Some(("rfc822msgid", id)) => {
            header("Message-ID").trim_matches(['<', '>'])
                == id.trim_matches(['<', '>']).to_lowercase()
        }
        Some(("from", who)) => header("From").contains(&who.to_lowercase()),
        Some(("to", who)) => header("To").contains(&who.to_lowercase()),
        Some(("cc", who)) => header("Cc").contains(&who.to_lowercase()),
        Some(("filename", name)) => mime.parts().any(|part| {
            has_name(&part)
                && part
                    .file_name()
                    .as_str()
                    .to_lowercase()
                    .contains(&name.to_lowercase())
        }),
        Some(("larger", size)) => message.raw.len() > size.parse().ok()?,
        Some(("smaller", size)) => message.raw.len() < size.parse().ok()?,
        Some(("in", "inbox")) => message.labels.contains("INBOX"),
        Some(("in", "sent")) => message.labels.contains("SENT"),
        Some(("in", "drafts")) => message.labels.contains("DRAFT"),
        Some(("subject", what)) => header("Subject").contains(&what.to_lowercase()),
        Some(("is", "unread")) => message.labels.contains("UNREAD"),
        Some(("is", "read")) => !message.labels.contains("UNREAD"),
        Some(("is", "starred")) => message.labels.contains("STARRED"),
        Some(_) => return None,
        None => String::from_utf8_lossy(&message.raw)
            .to_lowercase()
            .contains(&word.to_lowercase()),
    })
}

fn strings(value: &Value) -> BTreeSet<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|text| text.as_str().map(str::to_owned))
        .collect()
}

fn percent_decoded(segment: &str) -> String {
    let pair = format!("x={}", segment.replace('+', "%2B"));
    url::form_urlencoded::parse(pair.as_bytes())
        .next()
        .map(|(_, value)| value.into_owned())
        .unwrap_or_default()
}

/// The message with another `Message-ID`.
fn with_message_id(raw: &[u8], id: &str) -> Vec<u8> {
    let mut out = format!("Message-ID: {id}\r\n").into_bytes();
    let (mut in_header, mut skipping) = (true, false);
    for line in raw.split_inclusive(|byte| *byte == b'\n') {
        if in_header {
            if line.trim_ascii().is_empty() {
                in_header = false;
            } else {
                let folded = matches!(line.first(), Some(b' ' | b'\t'));
                let name = line.to_ascii_lowercase();
                skipping = if folded {
                    skipping
                } else {
                    name.starts_with(b"message-id:")
                };
                if skipping {
                    continue;
                }
            }
        }
        out.extend_from_slice(line);
    }
    out
}
