//! The account manager's test bench: a fake identity platform (`wiremock`) that answers with
//! Microsoft's shapes and fake values only, a keyring in memory that fails where a test says, a
//! database (the real store in a temporary folder) that fails where a test says, and a browser
//! that follows the sign-in page's redirect the way the user's would.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use my_mail_auth::{
    AccountIdentity, AccountSecret, Ask, AuthConfig, Authenticator, CredentialStoreError,
    IdentityPlatform, KeyEntry, RefreshToken, RetryPolicy, SystemError,
};
use my_mail_model::{
    Account, AccountId, Capabilities, DavServers, DisplayName, Identity, IdentityKey, MailServers,
    NewAccount, Permissions, SentCopy, ServerId,
};
use my_mail_store::{
    DavDeclined, NotOnServer, OwnClient, OwnClientNeeds, OwnClientResult, SentCopies, Store,
    StoreError,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use url::Url;
use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers};

use crate::accounts::manager::{Input, writes_lock};
use crate::accounts::portal::BrowserError;
use crate::accounts::ports::{Browser, Records, Vault};
use crate::accounts::tokens::{Shared, TokenService};
use crate::accounts::{
    AccountPermissions, AccountSummary, Beside, KeyringState, ParentWindow, SignInState, assemble,
};
use crate::event::{EventSink, Events};
use crate::status::StatusCell;
use crate::test_server::own_server;
use crate::{Command, Event};
use my_mail_sync::Connectivity;

/// An organisation's app registration in the fake directory.
pub(super) const CLIENT: &str = "00001111-aaaa-2222-bbbb-3333cccc4444";
/// Another one.
pub(super) const OTHER_CLIENT: &str = "55556666-aaaa-7777-bbbb-8888cccc9999";
/// The fake work directory.
pub(super) const TENANT: &str = "aaaabbbb-0000-cccc-1111-dddd2222eeee";
/// Microsoft's directory of personal accounts (public, the same for everyone).
pub(super) const PERSONAL: &str = "9188040d-6c67-4c5b-b112-36a304b66dad";

/// How long a test waits for an event before it fails.
pub(super) const PATIENCE: Duration = Duration::from_secs(20);

/// Someone who signs in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Person {
    pub(super) object: String,
    pub(super) tenant: String,
    pub(super) username: Option<String>,
    pub(super) name: Option<String>,
}

impl Person {
    /// Person `n` of the work directory: `person{n}@example.com`, "Test Person {n}".
    pub(super) fn work(n: u32) -> Self {
        Self {
            object: format!("{n:08x}-bbbb-3333-cccc-4444dddd5555"),
            tenant: TENANT.to_owned(),
            username: Some(format!("person{n}@example.com")),
            name: Some(format!("Test Person {n}")),
        }
    }

    /// Person `n` with a personal account.
    pub(super) fn personal(n: u32) -> Self {
        Self {
            tenant: PERSONAL.to_owned(),
            username: Some(format!("person{n}@example.org")),
            ..Self::work(n)
        }
    }

    pub(super) fn key(&self) -> IdentityKey {
        IdentityKey {
            tenant_id: self.tenant.parse().unwrap(),
            object_id: self.object.parse().unwrap(),
        }
    }

    pub(super) fn address(&self) -> String {
        self.username.clone().unwrap()
    }
}

/// How the fake platform answers a refresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refresh {
    /// New tokens (the refresh token rotates).
    Rotate,
    /// `invalid_grant`: the refresh token no longer works.
    Refuse,
    /// The service is unavailable (503), every time.
    Unavailable,
}

/// What the fake platform does next.
#[derive(Debug)]
pub(super) struct Script {
    /// Who signs in with the next code.
    pub(super) person: Person,
    /// An error to answer the next code redemption with: status and body.
    pub(super) code_error: Option<(u16, Value)>,
    pub(super) refresh: Refresh,
    /// How long a refresh's answer takes.
    pub(super) refresh_delay: Duration,
    /// What it grants beside what every account gets: what was asked for, unless it was taken back.
    pub(super) is_further_taken_back: bool,
    /// The same for old mail at Outlook's mail server, and with this answer.
    pub(super) old_mail_error: Option<Value>,
    /// Every refresh token issued, with whom it belongs to.
    issued: HashMap<String, Person>,
    serial: u32,
}

/// The fake identity platform.
pub(super) struct Platform {
    pub(super) server: MockServer,
    pub(super) script: Arc<Mutex<Script>>,
    /// Where the authenticator is sent: the fake platform, or nowhere.
    base: Url,
    /// While offline: holds the port of `base` without listening on it, so that connections are
    /// refused and no other test can be given the port.
    closed: Mutex<Option<tokio::net::TcpSocket>>,
}

impl Platform {
    pub(super) async fn start() -> Self {
        let server = own_server().await;
        let script = Arc::new(Mutex::new(Script {
            person: Person::work(1),
            code_error: None,
            refresh: Refresh::Rotate,
            refresh_delay: Duration::ZERO,
            is_further_taken_back: false,
            old_mail_error: None,
            issued: HashMap::new(),
            serial: 0,
        }));
        let answering = Arc::clone(&script);
        Mock::given(matchers::method("POST"))
            .and(matchers::path_regex(r"^/[^/]+/oauth2/v2\.0/token$"))
            .respond_with(move |request: &Request| answer(&answering, request))
            .mount(&server)
            .await;
        let base = Url::parse(&server.uri()).unwrap();
        Self {
            server,
            script,
            base,
            closed: Mutex::new(None),
        }
    }

    /// A platform nobody can reach: its port refuses connections, until [`Self::come_online`].
    pub(super) async fn offline() -> Self {
        let mut platform = Self::start().await;
        let closed = tokio::net::TcpSocket::new_v4().unwrap();
        closed.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let port = closed.local_addr().unwrap().port();
        *platform.closed.lock().unwrap() = Some(closed);
        platform.base = Url::parse(&format!("http://127.0.0.1:{port}")).unwrap();
        platform
    }

    /// An offline platform becomes reachable: its port forwards to the fake platform from now on.
    pub(super) fn come_online(&self) {
        let closed = self.closed.lock().unwrap().take();
        let listener = closed.expect("the platform is offline").listen(64).unwrap();
        let target = *self.server.address();
        tokio::spawn(async move {
            while let Ok((mut incoming, _)) = listener.accept().await {
                tokio::spawn(async move {
                    if let Ok(mut outgoing) = tokio::net::TcpStream::connect(target).await {
                        let _ = tokio::io::copy_bidirectional(&mut incoming, &mut outgoing).await;
                    }
                });
            }
        });
    }

    pub(super) fn config(&self) -> AuthConfig {
        let platform = IdentityPlatform::at(self.base.clone()).unwrap();
        AuthConfig::default()
            .with_platform(platform)
            .with_timeouts(Duration::from_secs(5), Duration::from_secs(10))
            .with_retry(RetryPolicy::new(
                1,
                Duration::from_millis(10),
                Duration::from_millis(50),
            ))
    }

    pub(super) fn authenticator(&self) -> Authenticator {
        Authenticator::new(&self.config()).unwrap()
    }

    /// The next code is redeemed by `person`.
    pub(super) fn signs_in(&self, person: &Person) {
        self.script.lock().unwrap().person = person.clone();
    }

    /// The next code redemption fails with this answer.
    pub(super) fn refuses_code(&self, status: u16, body: Value) {
        self.script.lock().unwrap().code_error = Some((status, body));
    }

    pub(super) fn refreshes(&self, refresh: Refresh) {
        self.script.lock().unwrap().refresh = refresh;
    }

    /// Refreshes are answered after `delay`.
    pub(super) fn refreshes_after(&self, delay: Duration) {
        self.script.lock().unwrap().refresh_delay = delay;
    }

    /// `token` is a refresh token Microsoft issued to `person`.
    pub(super) fn issue(&self, token: &str, person: &Person) {
        self.script
            .lock()
            .unwrap()
            .issued
            .insert(token.to_owned(), person.clone());
    }

    /// The token requests received so far, as form fields.
    pub(super) async fn token_requests(&self) -> Vec<HashMap<String, String>> {
        self.server
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .map(form)
            .collect()
    }

    /// How many refreshes were asked for.
    pub(super) async fn refreshes_asked(&self) -> usize {
        self.token_requests()
            .await
            .iter()
            .filter(|form| form.get("grant_type").map(String::as_str) == Some("refresh_token"))
            .count()
    }
}

fn form(request: &Request) -> HashMap<String, String> {
    url::form_urlencoded::parse(&request.body)
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect()
}

fn answer(script: &Mutex<Script>, request: &Request) -> ResponseTemplate {
    let form = form(request);
    let mut script = script.lock().unwrap();
    let client = form.get("client_id").cloned().unwrap_or_default();
    let mut delay = Duration::ZERO;
    let asked = form.get("scope").cloned().unwrap_or_default();
    let further: Vec<&str> = asked
        .split(' ')
        .filter(|scope| !my_mail_auth::SCOPES.contains(scope))
        .collect();
    let is_for_imap = asked.contains(my_mail_auth::IMAP_PERMISSION);
    if is_for_imap && asked != format!("{} offline_access", my_mail_auth::IMAP_PERMISSION) {
        // "must all be from a single resource"
        return json_response(
            400,
            &error_body("invalid_scope", 28000, "One resource only."),
        );
    }
    if is_for_imap && let Some(error) = &script.old_mail_error {
        return json_response(400, error);
    }
    if script.is_further_taken_back && !is_for_imap && !further.is_empty() {
        let text = "The user or administrator has not consented to use the application.";
        return json_response(400, &error_body("invalid_grant", 65001, text));
    }
    let person = match form.get("grant_type").map(String::as_str) {
        Some("authorization_code") => {
            if let Some((status, body)) = script.code_error.take() {
                return json_response(status, &body);
            }
            script.person.clone()
        }
        Some("refresh_token") => {
            let presented = form.get("refresh_token").cloned().unwrap_or_default();
            match (script.refresh, script.issued.get(&presented)) {
                (Refresh::Unavailable, _) => {
                    return json_response(503, &error_body("temporarily_unavailable", 503, ""));
                }
                (Refresh::Refuse, _) | (Refresh::Rotate, None) => {
                    return json_response(
                        400,
                        &error_body(
                            "invalid_grant",
                            700_082,
                            "The refresh token has expired due to inactivity.",
                        ),
                    );
                }
                (Refresh::Rotate, Some(person)) => {
                    delay = script.refresh_delay;
                    person.clone()
                }
            }
        }
        _ => return json_response(400, &error_body("unsupported_grant_type", 70003, "")),
    };
    script.serial += 1;
    let serial = script.serial;
    let refresh = format!("FAKE-REFRESH-TOKEN-{serial}");
    let further = further.iter().fold(String::new(), |granted, scope| {
        granted + " https://graph.microsoft.com/" + scope
    });
    script.issued.insert(refresh.clone(), person.clone());
    if is_for_imap {
        // No ID token: `openid` is not asked for.
        return json_response(
            200,
            &json!({
                "token_type": "Bearer",
                "scope": asked.trim_end_matches(" offline_access"),
                "expires_in": 3599,
                "ext_expires_in": 3599,
                "access_token": format!("FAKE-IMAP-TOKEN-{serial}"),
                "refresh_token": refresh,
            }),
        )
        .set_delay(delay);
    }
    json_response(
        200,
        &json!({
            "token_type": "Bearer",
            "scope": format!("openid profile email https://graph.microsoft.com/Calendars.ReadWrite https://graph.microsoft.com/Mail.ReadWrite https://graph.microsoft.com/Mail.Send https://graph.microsoft.com/MailboxSettings.ReadWrite https://graph.microsoft.com/User.Read{further}"),
            "expires_in": 3599,
            "ext_expires_in": 3599,
            "access_token": format!("FAKE-ACCESS-TOKEN-{serial}"),
            "refresh_token": refresh,
            "id_token": id_token(&person, &client),
        }),
    )
    .set_delay(delay)
}

/// An error answer in Microsoft's shape (fake trace and correlation ids).
pub(super) fn error_body(error: &str, code: u32, description: &str) -> Value {
    json!({
        "error": error,
        "error_description": format!(
            "AADSTS{code}: {description}\r\nTrace ID: 0000aaaa-11bb-cccc-dd22-eeeeee333333\r\n\
             Correlation ID: aaaa0000-bb11-2222-33cc-444444dddddd\r\nTimestamp: 2026-12-15 09:30:00Z"
        ),
        "error_codes": [code],
        "timestamp": "2026-12-15 09:30:00Z",
        "trace_id": "0000aaaa-11bb-cccc-dd22-eeeeee333333",
        "correlation_id": "aaaa0000-bb11-2222-33cc-444444dddddd",
        "error_uri": format!("https://login.microsoftonline.com/error?code={code}"),
    })
}

fn json_response(status: u16, body: &Value) -> ResponseTemplate {
    ResponseTemplate::new(status)
        .insert_header("content-type", "application/json; charset=utf-8")
        .insert_header("cache-control", "no-store, no-cache")
        .set_body_string(body.to_string())
}

/// An unsigned ID token (the signature is a placeholder) with Microsoft's v2 claims.
fn id_token(person: &Person, client: &str) -> String {
    let mut claims = json!({
        "ver": "2.0",
        "iss": format!("https://login.microsoftonline.com/{}/v2.0", person.tenant),
        "sub": "fake-pairwise-subject",
        "aud": client,
        "exp": 4_000_000_000_u64,
        "iat": 1_765_000_000_u64,
        "nbf": 1_765_000_000_u64,
        "oid": person.object,
        "tid": person.tenant,
    });
    if let Some(username) = &person.username {
        claims["preferred_username"] = json!(username);
    }
    if let Some(name) = &person.name {
        claims["name"] = json!(name);
    }
    let header = URL_SAFE_NO_PAD.encode(br#"{"typ":"JWT","alg":"RS256","kid":"fake-key"}"#);
    format!(
        "{header}.{}.ZmFrZS1zaWduYXR1cmU",
        URL_SAFE_NO_PAD.encode(claims.to_string())
    )
}

/// What the fake browser does with the next page it is asked to open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Visit {
    /// The user signs in: the browser follows the redirect with a code.
    Follow,
    /// The user turns the sign-in down (`access_denied`).
    Deny,
    /// The page opens and the user does nothing (yet).
    Linger,
    /// The browser does not open; the portal answers with this code.
    Fail(u32),
}

#[derive(Default)]
struct BrowserState {
    visits: Mutex<VecDeque<Visit>>,
    opened: Mutex<Vec<(String, ParentWindow)>>,
}

/// The browser.
#[derive(Clone, Default)]
pub(super) struct FakeBrowser(Arc<BrowserState>);

impl FakeBrowser {
    /// What the next pages do, in order; after them, every page is followed.
    pub(super) fn will(&self, visits: &[Visit]) {
        self.0.visits.lock().unwrap().extend(visits.iter().copied());
    }

    /// Every page opened, with its window.
    pub(super) fn opened(&self) -> Vec<(String, ParentWindow)> {
        self.0.opened.lock().unwrap().clone()
    }
}

impl Browser for FakeBrowser {
    fn open(
        &self,
        url: &str,
        window: &ParentWindow,
    ) -> impl std::future::Future<Output = Result<(), BrowserError>> + Send {
        std::future::ready(self.visit(url, window))
    }
}

impl FakeBrowser {
    fn visit(&self, url: &str, window: &ParentWindow) -> Result<(), BrowserError> {
        self.0
            .opened
            .lock()
            .unwrap()
            .push((url.to_owned(), window.clone()));
        let visit = self
            .0
            .visits
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Visit::Follow);
        let url = url.to_owned();
        match visit {
            Visit::Follow => {
                tokio::spawn(async move { follow(&url, &[("code", "fake-code")]).await });
            }
            Visit::Deny => {
                tokio::spawn(async move {
                    follow(
                        &url,
                        &[
                            ("error", "access_denied"),
                            ("error_description", "The user declined."),
                        ],
                    )
                    .await
                });
            }
            Visit::Linger => {}
            Visit::Fail(code) => return Err(BrowserError::Refused(code)),
        }
        Ok(())
    }
}

/// The browser follows the sign-in page's redirect back to my-mail with `fields` and the
/// page's `state`. Returns the HTTP status my-mail's listener answered with, or `None` when
/// nobody listens any more.
pub(super) async fn follow(authorize_url: &str, fields: &[(&str, &str)]) -> Option<u16> {
    let url = Url::parse(authorize_url).unwrap();
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let answer = {
        let mut answer = url::form_urlencoded::Serializer::new(String::new());
        for (key, value) in fields {
            answer.append_pair(key, value);
        }
        answer.append_pair("state", &query["state"]);
        answer.finish()
    };
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let back = Url::parse(&format!("{}/?{answer}", query["redirect_uri"])).unwrap();
    my_mail_auth::guard::local_only(&back);
    client
        .get(back)
        .send()
        .await
        .ok()
        .map(|response| response.status().as_u16())
}

/// One keyring operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Op {
    Save,
    SaveQuietly,
    Load,
    Delete,
    /// Looking whether it is locked; not in [`FakeVault::calls`], as nothing is read or written.
    Check,
}

/// How the keyring in memory is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Door {
    #[default]
    Open,
    Locked,
    Missing,
}

/// A keyring in memory.
#[derive(Default)]
pub(crate) struct FakeVault {
    tokens: Mutex<HashMap<IdentityKey, String>>,
    /// The passwords of the others.
    secrets: Mutex<HashMap<Identity, AccountSecret>>,
    /// The passphrases of private keys.
    passphrases: Mutex<HashMap<KeyEntry, SecretString>>,
    failures: Mutex<HashMap<Op, VecDeque<CredentialStoreError>>>,
    gates: Mutex<HashMap<Op, oneshot::Receiver<()>>>,
    calls: Mutex<Vec<Op>>,
    door: Mutex<Door>,
    /// What the user does with the next windows that ask to unlock it: opens it, or closes the window.
    answers: Mutex<VecDeque<bool>>,
    windows: AtomicUsize,
    /// It is locked only as the system asks first about a new version.
    is_new_version: AtomicBool,
    /// It says "saved" and keeps nothing.
    forgets: AtomicBool,
}

/// A keyring error that names no real service.
pub(crate) fn unavailable() -> CredentialStoreError {
    CredentialStoreError::Unavailable(SystemError::new("no session bus in this test"))
}

pub(crate) fn failed() -> CredentialStoreError {
    CredentialStoreError::Failed(SystemError::new("the keyring failed in this test"))
}

impl FakeVault {
    /// The next `op` fails with `error`.
    pub(crate) fn fail(&self, op: Op, error: CredentialStoreError) {
        self.failures
            .lock()
            .unwrap()
            .entry(op)
            .or_default()
            .push_back(error);
    }

    /// The next `op` waits until the returned sender is used (or dropped).
    pub(crate) fn hold(&self, op: Op) -> oneshot::Sender<()> {
        let (open, gate) = oneshot::channel();
        self.gates.lock().unwrap().insert(op, gate);
        open
    }

    /// The keyring is locked, opened or gone, as if somebody else did it.
    pub(crate) fn set_door(&self, door: Door) {
        *self.door.lock().unwrap() = door;
    }

    /// my-mail was updated, and the system would ask about that.
    pub(crate) fn was_updated(&self) {
        self.is_new_version.store(true, Ordering::SeqCst);
        self.set_door(Door::Locked);
    }

    /// The user opens the keyring in the next window (`true`), or closes that window.
    pub(crate) fn will_answer(&self, opens: bool) {
        self.answers.lock().unwrap().push_back(opens);
    }

    /// Open, after asking the user if that is allowed.
    async fn opened(&self, ask: Ask) -> Result<(), CredentialStoreError> {
        match ask {
            Ask::User => self.unlock().await,
            Ask::Nobody => self.check().await,
        }
    }

    /// From now on it says that it saved a passphrase, and keeps none.
    pub(crate) fn forgets(&self) {
        self.forgets.store(true, Ordering::SeqCst);
    }

    /// How many passphrases of keys are in it.
    pub(crate) fn passphrases(&self) -> usize {
        self.passphrases.lock().unwrap().len()
    }

    /// Takes the passphrase of a key out, as the user could in the keyring's own application.
    pub(crate) fn lose(&self, entry: &KeyEntry) {
        self.passphrases.lock().unwrap().remove(entry);
    }

    /// How often the system's window came up.
    pub(crate) fn windows(&self) -> usize {
        self.windows.load(Ordering::SeqCst)
    }

    /// Puts a token in, as an earlier run would have.
    pub(crate) fn put(&self, key: IdentityKey, token: &str) {
        self.tokens.lock().unwrap().insert(key, token.to_owned());
    }

    /// Takes a token out, as the user could in the keyring's own application.
    pub(crate) fn take(&self, key: &IdentityKey) {
        self.tokens.lock().unwrap().remove(key);
    }

    /// The token of `key`.
    pub(crate) fn token(&self, key: &IdentityKey) -> Option<String> {
        self.tokens.lock().unwrap().get(key).cloned()
    }

    /// What `identity` signs in with at its mail servers.
    pub(crate) fn secret(&self, identity: &Identity) -> Option<AccountSecret> {
        self.secrets.lock().unwrap().get(identity).cloned()
    }

    /// Everything that is kept for accounts at mail servers.
    pub(crate) fn everything(&self) -> HashMap<Identity, AccountSecret> {
        self.secrets.lock().unwrap().clone()
    }

    /// Has `everything` again, as if my-mail had been stopped then.
    pub(crate) fn has_again(&self, everything: HashMap<Identity, AccountSecret>) {
        *self.secrets.lock().unwrap() = everything;
    }

    /// How many accounts have passwords here.
    pub(crate) fn secrets(&self) -> usize {
        self.secrets.lock().unwrap().len()
    }

    /// Every key with a token.
    pub(crate) fn keys(&self) -> Vec<IdentityKey> {
        let mut keys: Vec<IdentityKey> = self.tokens.lock().unwrap().keys().copied().collect();
        keys.sort_by_key(IdentityKey::keyring_key);
        keys
    }

    pub(crate) fn calls(&self) -> Vec<Op> {
        self.calls.lock().unwrap().clone()
    }

    async fn enter(&self, op: Op) -> Result<(), CredentialStoreError> {
        if op != Op::Check {
            self.calls.lock().unwrap().push(op);
        }
        let gate = self.gates.lock().unwrap().remove(&op);
        if let Some(gate) = gate {
            let _ = gate.await;
        }
        match self
            .failures
            .lock()
            .unwrap()
            .get_mut(&op)
            .and_then(VecDeque::pop_front)
        {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

impl Vault for FakeVault {
    async fn save(
        &self,
        account: &AccountIdentity,
        token: &RefreshToken,
    ) -> Result<(), CredentialStoreError> {
        self.enter(Op::Save).await?;
        self.unlock().await?;
        self.put(account.id, token.expose_secret());
        Ok(())
    }

    async fn load_secret(
        &self,
        account: &Identity,
    ) -> Result<Option<AccountSecret>, CredentialStoreError> {
        self.enter(Op::Load).await?;
        self.check().await?;
        Ok(self.secret(account))
    }

    async fn save_secret(
        &self,
        account: &Identity,
        secret: &AccountSecret,
    ) -> Result<(), CredentialStoreError> {
        self.enter(Op::Save).await?;
        self.unlock().await?;
        let mut secrets = self.secrets.lock().unwrap();
        secrets.insert(account.clone(), secret.clone());
        Ok(())
    }

    async fn save_secret_quietly(
        &self,
        account: &Identity,
        secret: &AccountSecret,
    ) -> Result<(), CredentialStoreError> {
        self.enter(Op::SaveQuietly).await?;
        self.check().await?;
        let mut secrets = self.secrets.lock().unwrap();
        secrets.insert(account.clone(), secret.clone());
        Ok(())
    }

    async fn save_quietly(
        &self,
        account: &AccountIdentity,
        token: &RefreshToken,
    ) -> Result<(), CredentialStoreError> {
        self.enter(Op::SaveQuietly).await?;
        self.check().await?;
        self.put(account.id, token.expose_secret());
        Ok(())
    }

    async fn load(
        &self,
        account: &IdentityKey,
    ) -> Result<Option<RefreshToken>, CredentialStoreError> {
        self.enter(Op::Load).await?;
        self.check().await?;
        Ok(self.token(account).map(RefreshToken::new))
    }

    async fn delete(&self, account: &Identity, ask: Ask) -> Result<(), CredentialStoreError> {
        self.enter(Op::Delete).await?;
        if ask == Ask::User {
            self.unlock().await?;
        }
        self.check().await?;
        if let Some(key) = account.microsoft() {
            self.tokens.lock().unwrap().remove(key);
        }
        self.secrets.lock().unwrap().remove(account);
        Ok(())
    }

    async fn save_passphrase(
        &self,
        entry: KeyEntry,
        passphrase: &SecretString,
        ask: Ask,
    ) -> Result<(), CredentialStoreError> {
        self.enter(Op::Save).await?;
        self.opened(ask).await?;
        if !self.forgets.load(Ordering::SeqCst) {
            let mut all = self.passphrases.lock().unwrap();
            all.insert(entry, passphrase.clone());
        }
        Ok(())
    }

    async fn load_passphrase(
        &self,
        entry: KeyEntry,
        ask: Ask,
    ) -> Result<Option<SecretString>, CredentialStoreError> {
        self.enter(Op::Load).await?;
        self.opened(ask).await?;
        Ok(self.passphrases.lock().unwrap().get(&entry).cloned())
    }

    async fn delete_passphrase(
        &self,
        entry: KeyEntry,
        ask: Ask,
    ) -> Result<(), CredentialStoreError> {
        self.enter(Op::Delete).await?;
        self.opened(ask).await?;
        self.passphrases.lock().unwrap().remove(&entry);
        Ok(())
    }

    async fn check(&self) -> Result<(), CredentialStoreError> {
        self.enter(Op::Check).await?;
        match *self.door.lock().unwrap() {
            Door::Open => Ok(()),
            Door::Locked => Err(CredentialStoreError::Locked),
            Door::Missing => Err(unavailable()),
        }
    }

    fn asks_about_new_version(&self) -> impl Future<Output = bool> + Send {
        let is_locked = *self.door.lock().unwrap() == Door::Locked;
        std::future::ready(is_locked && self.is_new_version.load(Ordering::SeqCst))
    }

    async fn unlock(&self) -> Result<(), CredentialStoreError> {
        self.check().await.or_else(|error| match error {
            CredentialStoreError::Locked => {
                self.windows.fetch_add(1, Ordering::SeqCst);
                let answer = self.answers.lock().unwrap().pop_front();
                if answer == Some(true) {
                    self.is_new_version.store(false, Ordering::SeqCst);
                    self.set_door(Door::Open);
                    Ok(())
                } else {
                    Err(CredentialStoreError::Locked)
                }
            }
            other => Err(other),
        })
    }

    fn look_every(&self) -> Duration {
        Duration::from_millis(50)
    }
}

/// One database request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Call {
    Accounts,
    Account,
    AddPending,
    SetPending,
    Reorder,
    Remove,
    MailServers,
    ChangeServers,
    OwnClientNeeds,
    UseOwnClient,
    NoteEntry,
    EntriesToRemove,
    EntryRemoved,
    DavServers,
    StarsHere,
    SetDavServers,
    SetGranted,
    NotOnServer,
    SetDavDeclined,
    SentCopies,
    ChooseSentCopy,
    Rename,
    NameFromSent,
    NoteGuessed,
}

/// The real store, with failures where a test asks for them.
#[derive(Clone)]
pub(super) struct FaultyRecords {
    pub(super) store: Store,
    failures: Arc<Mutex<HashMap<Call, VecDeque<StoreError>>>>,
    /// Holds the next change of servers.
    gate: Arc<Mutex<Option<oneshot::Receiver<()>>>>,
    /// What every change of servers was told: whether it may lose something.
    anyway: Arc<Mutex<Vec<bool>>>,
}

impl FaultyRecords {
    pub(super) fn new(store: Store) -> Self {
        Self {
            store,
            failures: Arc::default(),
            gate: Arc::default(),
            anyway: Arc::default(),
        }
    }

    /// The database itself, for what reads it beside the manager.
    pub(super) const fn store(&self) -> &Store {
        &self.store
    }

    /// The next change of servers waits until the returned sender is used (or dropped).
    pub(super) fn hold_change(&self) -> oneshot::Sender<()> {
        let (open, gate) = oneshot::channel();
        *self.gate.lock().unwrap() = Some(gate);
        open
    }

    /// Whether each change of servers so far was allowed to lose something.
    pub(super) fn allowed(&self) -> Vec<bool> {
        self.anyway.lock().unwrap().clone()
    }

    /// The next `request` fails with `error`.
    pub(super) fn fail(&self, request: Call, error: StoreError) {
        self.failures
            .lock()
            .unwrap()
            .entry(request)
            .or_default()
            .push_back(error);
    }

    fn check(&self, request: Call) -> Result<(), StoreError> {
        match self
            .failures
            .lock()
            .unwrap()
            .get_mut(&request)
            .and_then(VecDeque::pop_front)
        {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

impl Records for FaultyRecords {
    async fn accounts(&self) -> Result<Vec<Account>, StoreError> {
        self.check(Call::Accounts)?;
        self.store.accounts().await
    }

    async fn account(&self, id: AccountId) -> Result<Option<Account>, StoreError> {
        self.check(Call::Account)?;
        self.store.account(id).await
    }

    async fn add_pending(&self, new: NewAccount) -> Result<Account, StoreError> {
        self.check(Call::AddPending)?;
        self.store.add_pending_account(new).await
    }

    async fn set_removal_pending(
        &self,
        id: AccountId,
        pending: bool,
    ) -> Result<Account, StoreError> {
        self.check(Call::SetPending)?;
        self.store.set_removal_pending(id, pending).await
    }

    async fn reorder(&self, order: Vec<AccountId>) -> Result<Vec<Account>, StoreError> {
        self.check(Call::Reorder)?;
        self.store.reorder_accounts(order).await
    }

    async fn remove(&self, id: AccountId) -> Result<Account, StoreError> {
        self.check(Call::Remove)?;
        self.store.remove_account(id).await
    }

    async fn mail_servers(&self, id: AccountId) -> Result<Option<MailServers>, StoreError> {
        self.check(Call::MailServers)?;
        self.store.mail_servers(id).await
    }

    async fn change_servers(
        &self,
        id: AccountId,
        mail: MailServers,
        dav: DavServers,
        anyway: bool,
    ) -> Result<bool, StoreError> {
        self.anyway.lock().unwrap().push(anyway);
        let gate = self.gate.lock().unwrap().take();
        if let Some(gate) = gate {
            let _ = gate.await;
        }
        self.check(Call::ChangeServers)?;
        Records::change_servers(&self.store, id, mail, dav, anyway).await
    }

    async fn folder_addresses(
        &self,
        id: AccountId,
    ) -> Result<HashMap<ServerId, String>, StoreError> {
        self.store.folder_addresses(id).await
    }

    async fn own_client_needs(&self, id: AccountId) -> Result<OwnClientNeeds, StoreError> {
        self.check(Call::OwnClientNeeds)?;
        self.store.own_client_needs(id).await
    }

    async fn use_own_client(
        &self,
        id: AccountId,
        with: OwnClient,
    ) -> Result<OwnClientResult, StoreError> {
        self.anyway.lock().unwrap().push(false);
        let gate = self.gate.lock().unwrap().take();
        if let Some(gate) = gate {
            let _ = gate.await;
        }
        self.check(Call::UseOwnClient)?;
        Records::use_own_client(&self.store, id, with).await
    }

    async fn note_entry(&self, entry: Identity) -> Result<(), StoreError> {
        self.check(Call::NoteEntry)?;
        self.store.note_entry_to_remove(entry).await
    }

    async fn entries_to_remove(&self) -> Result<Vec<Identity>, StoreError> {
        self.check(Call::EntriesToRemove)?;
        self.store.entries_to_remove().await
    }

    async fn entry_removed(&self, entry: Identity) -> Result<(), StoreError> {
        self.check(Call::EntryRemoved)?;
        self.store.entry_removed(entry).await
    }

    async fn dav_servers(&self, id: AccountId) -> Result<DavServers, StoreError> {
        self.check(Call::DavServers)?;
        self.store.dav_servers(id).await
    }

    async fn stars_here(&self, id: AccountId) -> Result<u32, StoreError> {
        self.check(Call::StarsHere)?;
        self.store.stars_here(id).await
    }

    async fn set_dav_servers(&self, id: AccountId, servers: DavServers) -> Result<(), StoreError> {
        self.check(Call::SetDavServers)?;
        Records::set_dav_servers(&self.store, id, servers).await
    }

    async fn permissions(&self, id: AccountId) -> Result<Permissions, StoreError> {
        Records::permissions(&self.store, id).await
    }

    async fn set_granted(
        &self,
        id: AccountId,
        permissions: Permissions,
        can: Capabilities,
    ) -> Result<(), StoreError> {
        self.check(Call::SetGranted)?;
        Records::set_granted(&self.store, id, permissions, can).await
    }

    async fn capabilities(&self, id: AccountId) -> Result<Capabilities, StoreError> {
        self.store.capabilities(id).await
    }

    async fn dav_declined(&self, id: AccountId) -> Result<DavDeclined, StoreError> {
        self.store.dav_declined(id).await
    }

    async fn set_dav_declined(&self, id: AccountId, wanted: DavDeclined) -> Result<(), StoreError> {
        self.check(Call::SetDavDeclined)?;
        self.store.set_dav_declined(id, wanted).await
    }

    async fn sent_copies(&self, id: AccountId) -> Result<SentCopies, StoreError> {
        self.check(Call::SentCopies)?;
        self.store.sent_copies(id).await
    }

    async fn choose_sent_copy(&self, id: AccountId, choice: SentCopy) -> Result<(), StoreError> {
        self.check(Call::ChooseSentCopy)?;
        self.store.choose_sent_copy(id, choice).await
    }

    async fn rename(&self, id: AccountId, name: DisplayName) -> Result<Account, StoreError> {
        self.check(Call::Rename)?;
        self.store.rename_account(id, name).await
    }

    async fn name_from_sent(&self, id: AccountId) -> Result<Option<Account>, StoreError> {
        self.check(Call::NameFromSent)?;
        self.store.name_account_from_sent(id).await
    }

    async fn folders_are_guessed(&self, id: AccountId) -> Result<bool, StoreError> {
        self.store.folders_are_guessed(id).await
    }

    async fn note_folders_guessed(&self, id: AccountId) -> Result<(), StoreError> {
        self.check(Call::NoteGuessed)?;
        self.store.note_folders_guessed(id).await
    }

    async fn not_on_server(&self, id: AccountId) -> Result<NotOnServer, StoreError> {
        self.check(Call::NotOnServer)?;
        self.store.not_on_server(id).await
    }

    async fn close(self) -> Result<(), StoreError> {
        self.store.close().await
    }
}

/// A running account manager with everything around it.
pub(super) struct Bench {
    pub(super) platform: Platform,
    pub(super) dir: TempDir,
    pub(super) records: FaultyRecords,
    pub(super) vault: Arc<FakeVault>,
    pub(super) browser: FakeBrowser,
    pub(super) shared: Arc<Shared<Arc<FakeVault>>>,
    pub(super) status: StatusCell,
    /// The network monitor portal as the manager hears it; no portal ([`Connectivity::Unknown`])
    /// unless a test says otherwise.
    pub(super) network: watch::Sender<Connectivity>,
    pub(super) inputs: mpsc::UnboundedSender<Input>,
    events: Events,
    /// What was told about the keyring and not read yet.
    keyring: VecDeque<KeyringState>,
    /// The same about calendars and contacts beside a mail server.
    beside: VecDeque<Beside>,
    /// The same about what accounts allow.
    permissions: VecDeque<AccountPermissions>,
    manager: Option<JoinHandle<()>>,
    /// The list announced at start.
    pub(super) initial: Vec<AccountSummary>,
}

impl Bench {
    /// A manager over an empty database.
    pub(super) async fn start() -> Self {
        Self::start_over(tempfile::tempdir().unwrap(), Arc::default(), None).await
    }

    /// A manager over the database in `dir` and the keyring `vault`, as after a restart.
    pub(super) async fn start_over(
        dir: TempDir,
        vault: Arc<FakeVault>,
        platform: Option<Platform>,
    ) -> Self {
        let platform = match platform {
            Some(platform) => platform,
            None => Platform::start().await,
        };
        let store = Store::open(dir.path()).await.unwrap();
        let records = FaultyRecords::new(store);
        Self::start_with(dir, records, vault, platform).await
    }

    pub(super) async fn start_with(
        dir: TempDir,
        records: FaultyRecords,
        vault: Arc<FakeVault>,
        platform: Platform,
    ) -> Self {
        Self::start_prepared(dir, records, vault, platform, |_| {}).await
    }

    /// The same, after `prepare` saw what the manager shares with everybody.
    async fn start_prepared(
        dir: TempDir,
        records: FaultyRecords,
        vault: Arc<FakeVault>,
        platform: Platform,
        prepare: impl FnOnce(&Shared<Arc<FakeVault>>),
    ) -> Self {
        let browser = FakeBrowser::default();
        let (needs_tx, needs_rx) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared::new(
            platform.authenticator(),
            Arc::new(Arc::clone(&vault)),
            writes_lock(),
            needs_tx,
        ));
        prepare(&shared);
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let status = StatusCell::default();
        let (network, connectivity) = watch::channel(Connectivity::Unknown);
        let opened = assemble(
            records.clone(),
            Arc::clone(&shared),
            needs_rx,
            browser.clone(),
            connectivity,
            EventSink::new(event_tx),
            status.clone(),
        )
        .await
        .unwrap();
        status.init_accounts(opened.initial.len());
        let manager = tokio::spawn(opened.run);
        Self {
            platform,
            dir,
            records,
            vault,
            browser,
            shared,
            status,
            network,
            inputs: opened.inputs,
            events: Events::new(event_rx),
            keyring: VecDeque::new(),
            beside: VecDeque::new(),
            permissions: VecDeque::new(),
            manager: Some(manager),
            initial: opened.initial,
        }
    }

    pub(super) fn send(&self, command: Command) {
        self.inputs.send(Input::Command(command)).unwrap();
    }

    /// The next event that is not about the keyring or what is beside a mail server; those are for [`Bench::keyring`] and
    /// [`Bench::beside`].
    pub(super) async fn next(&mut self) -> Event {
        loop {
            match self.any().await {
                Event::Keyring(state) => self.keyring.push_back(state),
                Event::Beside(beside) => self.beside.push_back(beside),
                Event::Permissions(told) => self.permissions.push_back(told),
                other => return other,
            }
        }
    }

    /// The next thing that is told about calendars and contacts beside a mail server.
    pub(super) async fn beside(&mut self) -> Beside {
        loop {
            if let Some(beside) = self.beside.pop_front() {
                return beside;
            }
            match self.any().await {
                Event::Keyring(state) => self.keyring.push_back(state),
                Event::Beside(beside) => self.beside.push_back(beside),
                Event::Permissions(told) => self.permissions.push_back(told),
                other => panic!("expected calendars and contacts, got {other:?}"),
            }
        }
    }

    /// What an account allows, as it was told last; everything told up to now is taken.
    pub(super) fn permissions(&mut self) -> Vec<AccountPermissions> {
        self.permissions.drain(..).collect()
    }

    /// The next thing that is told about what an account allows, and the only one so far.
    pub(super) async fn permission_told(&mut self) -> AccountPermissions {
        while self.permissions.is_empty() {
            match self.any().await {
                Event::Keyring(state) => self.keyring.push_back(state),
                Event::Beside(beside) => self.beside.push_back(beside),
                Event::Permissions(told) => self.permissions.push_back(told),
                other => panic!("expected what is allowed, got {other:?}"),
            }
        }
        assert_eq!(self.permissions.len(), 1);
        self.permissions.pop_front().unwrap()
    }

    async fn any(&mut self) -> Event {
        tokio::time::timeout(PATIENCE, self.events.recv())
            .await
            .expect("an event in time")
            .expect("the manager is running")
    }

    /// The next thing that is told about the keyring.
    pub(super) async fn keyring(&mut self) -> KeyringState {
        if let Some(state) = self.keyring.pop_front() {
            return state;
        }
        loop {
            match self.any().await {
                Event::Keyring(state) => return state,
                Event::Beside(beside) => self.beside.push_back(beside),
                Event::Permissions(told) => self.permissions.push_back(told),
                other => panic!("expected the keyring, got {other:?}"),
            }
        }
    }

    /// The next event, which must be a sign-in state.
    pub(super) async fn state(&mut self) -> SignInState {
        match self.next().await {
            Event::SignIn { state, .. } => state,
            other => panic!("expected a sign-in state, got {other:?}"),
        }
    }

    /// The next event, which must be the list.
    pub(super) async fn list(&mut self) -> Vec<AccountSummary> {
        match self.next().await {
            Event::Accounts(list) => list,
            other => panic!("expected the list, got {other:?}"),
        }
    }

    /// The next event, which must be the status with this many accounts.
    pub(super) async fn count(&mut self, accounts: usize) {
        match self.next().await {
            Event::Status(status) => assert_eq!(status.accounts, accounts),
            other => panic!("expected the status, got {other:?}"),
        }
    }

    /// Asserts that nothing is told about the keyring within a short while, and nothing else either.
    pub(super) async fn keyring_quiet(&mut self) {
        self.quiet().await;
        assert!(self.keyring.is_empty(), "{:?}", self.keyring);
    }

    /// Asserts that no event comes within a short while. What is told about the keyring is kept for
    /// [`Bench::keyring`].
    pub(super) async fn quiet(&mut self) {
        // The manager answers within milliseconds; a quarter second without an event is silence.
        let until = tokio::time::Instant::now() + Duration::from_millis(250);
        while let Ok(Some(event)) = tokio::time::timeout_at(until, self.events.recv()).await {
            match event {
                Event::Keyring(state) => self.keyring.push_back(state),
                Event::Beside(beside) => self.beside.push_back(beside),
                Event::Permissions(told) => self.permissions.push_back(told),
                event => panic!("expected no event, got {event:?}"),
            }
        }
    }

    /// Adds `person` with my-mail's registration, through the whole flow, and returns the
    /// account. Expects the list to grow from `before` accounts.
    pub(super) async fn add(&mut self, person: &Person) -> AccountSummary {
        let before = self.status.get().accounts;
        self.platform.signs_in(person);
        self.send(Command::StartSignIn {
            attempt: crate::SignInAttempt::default(),
            target: crate::SignInTarget::Ours,
            window: ParentWindow::none(),
        });
        assert!(matches!(
            self.state().await,
            SignInState::WaitingForBrowser { .. }
        ));
        assert_eq!(self.state().await, SignInState::Finishing);
        let list = self.list().await;
        assert_eq!(list.len(), before + 1);
        self.count(before + 1).await;
        match self.state().await {
            SignInState::SignedIn { account } => {
                assert!(list.contains(&account));
                account
            }
            other => panic!("expected SignedIn, got {other:?}"),
        }
    }

    /// The accounts in the database.
    pub(super) async fn rows(&self) -> Vec<Account> {
        self.records.store.accounts().await.unwrap()
    }

    /// The token service of a visible account.
    pub(super) fn tokens(&self, id: AccountId) -> TokenService<Arc<FakeVault>> {
        self.shared
            .tokens(id)
            .expect("the account has a token service")
    }

    /// Stops the manager as the core does at quit, and returns what outlives it.
    pub(super) async fn stop(mut self) -> (TempDir, Arc<FakeVault>, Platform) {
        let (reply, done) = oneshot::channel();
        self.inputs.send(Input::Shutdown(reply)).unwrap();
        tokio::time::timeout(PATIENCE, done)
            .await
            .expect("the manager stops in time")
            .unwrap();
        self.manager.take().unwrap().await.unwrap();
        (self.dir, self.vault, self.platform)
    }

    /// Stops and starts again over the same database and keyring.
    pub(super) async fn restart(self) -> Self {
        let (dir, vault, platform) = self.stop().await;
        Self::start_over(dir, vault, Some(platform)).await
    }

    /// The same, after `prepare` saw what the new manager shares with everybody.
    pub(super) async fn restart_prepared(
        self,
        prepare: impl FnOnce(&Shared<Arc<FakeVault>>),
    ) -> Self {
        let (dir, vault, platform) = self.stop().await;
        let records = FaultyRecords::new(Store::open(dir.path()).await.unwrap());
        Self::start_prepared(dir, records, vault, platform, prepare).await
    }
}
