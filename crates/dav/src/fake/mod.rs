//! A fake calendar and contacts server on this computer, for the tests of this crate and of those above it.
//!
//! Built only with the `test-endpoints` feature. It keeps calendars and address books and answers as RFC 4918, 4791,
//! 6352, 6578, 5689 and 6638 say, over TLS with a certificate of its own, and it writes down whom a server would tell
//! about a meeting ([`FakeDav::told`]), so that a test can assert that nobody was invited twice. [`Manner`] makes it behave
//! as the servers do that don't keep to the standards, and [`FakeDav::fail`] makes any request go wrong. Where the standards
//! are silent it is an assumption; the real servers of `tests/servers` are asked too.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::missing_panics_doc,
    clippy::must_use_candidate,
    clippy::missing_errors_doc,
    clippy::similar_names,
    reason = "a tool of the tests: a wrong use of it has to end the test"
)]

mod net;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use my_mail_ical::{Address, Calendar};
use my_mail_net::Credential;
use tokio::net::TcpListener;
use tokio::task::JoinSet;

pub use net::Request;
use net::{Names, Response};

use crate::xml::{self, Element, PREFIXES, Space, escape};
use crate::{Dav, Kind, Limits, Service, TestNetwork};

/// The network of a real server without encryption at `port` of this computer: there it is `https://dav.example.org`, and
/// nothing else exists. It is there until the test ends.
pub async fn real(port: u16) -> TestNetwork {
    let mut tasks = JoinSet::new();
    let names = Names::start(&mut tasks).await;
    names.host("dav.example.org", [127, 0, 0, 1]);
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let own = listener.local_addr().unwrap().port();
    let (acceptor, root) = net::certificate(&["dav.example.org"]);
    tasks.spawn(net::pass_on(listener, acceptor, port));
    tasks.detach_all();
    TestNetwork {
        dns: names.address,
        ports: HashMap::from([(443, own)]),
        root,
    }
}

/// The user, by name and address, and the password.
pub const USER: &str = "ann@example.org";
/// The password.
pub const PASSWORD: &str = "correct horse";

/// How the server behaves where servers differ. The default is one that keeps to the standards and tells nobody.
#[derive(Debug, Clone)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each manner is one of its own"
)]
pub struct Manner {
    /// It keeps a record of changes.
    pub syncs: bool,
    /// It has a version of each collection.
    pub has_ctag: bool,
    /// It answers for several at once.
    pub multiget: bool,
    /// It can move.
    pub moves: bool,
    /// It tells people about meetings by itself.
    pub schedules: bool,
    /// It gives versions at all.
    pub has_versions: bool,
    /// Its versions are weak (`W/`), as behind a proxy that packs.
    pub weak: bool,
    /// Lists have another version of the same than the thing itself, as at Zoho.
    pub lists_other_versions: bool,
    /// It asks for a digest instead of the password.
    pub digest: bool,
    /// How many changes one report holds.
    pub page: usize,
    /// It adds a line to all that is saved.
    pub adds: bool,
    /// It leaves out these lines of all that is saved.
    pub drops: Vec<String>,
    /// It has room for a title of so many bytes, and cuts what is longer.
    pub title_room: usize,
    /// It saves new things under another name.
    pub renames: bool,
    /// It refuses a second one with the same `UID` in a collection.
    pub unique: bool,
    /// Lists leave these names out, though they are there.
    pub hides: BTreeSet<String>,
    /// Lists hold nothing, not even the collection.
    pub lists_nothing: bool,
    /// Lists hold the collection and nothing else, though there is more.
    pub lists_only_itself: bool,
    /// One request with this name in it makes the whole answer fail.
    pub poison: Option<String>,
    /// The host the homes are at, if another.
    pub home_host: Option<String>,
    /// It names no principal and no home.
    pub is_mute: bool,
}

impl Default for Manner {
    fn default() -> Self {
        Self {
            syncs: true,
            has_ctag: true,
            multiget: true,
            moves: true,
            schedules: false,
            has_versions: true,
            weak: false,
            lists_other_versions: false,
            digest: false,
            page: usize::MAX,
            adds: false,
            drops: Vec::new(),
            title_room: usize::MAX,
            renames: false,
            unique: true,
            hides: BTreeSet::new(),
            lists_nothing: false,
            lists_only_itself: false,
            poison: None,
            home_host: None,
            is_mute: false,
        }
    }
}

/// What goes wrong with one request.
#[derive(Debug, Clone)]
pub enum Fault {
    /// The connection ends before anything is done.
    LostRequest,
    /// It is done, and the connection ends without an answer.
    LostAnswer,
    /// It is done, and the answer ends after so many bytes.
    Cut(usize),
    /// It is done, and the answer comes after so long.
    Late(Duration),
    /// It is done, and the answer has only this status.
    DoneBut(u16),
    /// Nothing is done; this is the answer.
    Answer {
        /// Its status.
        status: u16,
        /// Its headers.
        headers: Vec<(String, String)>,
        /// Its body.
        body: Vec<u8>,
    },
}

impl Fault {
    /// Nothing is done, and the answer has only this status.
    pub fn status(status: u16) -> Self {
        Self::Answer {
            status,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    /// Nothing is done, and this body comes with `207`.
    pub fn body(body: impl Into<Vec<u8>>) -> Self {
        Self::Answer {
            status: 207,
            headers: vec![("content-type".into(), "application/xml".into())],
            body: body.into(),
        }
    }

    /// Nothing is done; the answer leads to another address.
    pub fn redirect(status: u16, to: &str) -> Self {
        Self::Answer {
            status,
            headers: vec![("location".into(), to.into())],
            body: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
struct Kept {
    text: Vec<u8>,
    version: u64,
}

#[derive(Debug, Clone)]
struct Shelf {
    kind: Kind,
    name: String,
    colour: String,
    privileges: Vec<&'static str>,
    /// Whose it is, when that is said.
    owner: Option<String>,
    is_subscribed: bool,
    items: BTreeMap<String, Kept>,
    /// What happened: the number of the change and the name.
    history: Vec<(u64, String)>,
    /// Marks from before this are no longer known.
    oldest: u64,
    max_size: Option<u64>,
}

struct Rule {
    method: String,
    path: String,
    fault: Fault,
    times: usize,
    /// So many of them are answered first.
    after: usize,
}

struct State {
    manner: Manner,
    shelves: BTreeMap<String, Shelf>,
    clock: u64,
    requests: Vec<Request>,
    rules: Vec<Rule>,
    told: Vec<String>,
    /// The calendar invitations are put into, and whether that is said.
    main: String,
    says_main: bool,
    password: String,
    /// Who is busy when, as `FREEBUSY` has it.
    busy: HashMap<String, String>,
}

/// The server, its names and its certificate. It ends with the last of its clones: a test that starts hundreds of them one after
/// another would run out of open files, of which macOS allows 256.
#[derive(Clone)]
pub struct FakeDav {
    state: Arc<Mutex<State>>,
    names: Names,
    network: TestNetwork,
    /// What answers. Dropped, it is ended.
    _tasks: Arc<JoinSet<()>>,
}

impl std::fmt::Debug for FakeDav {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("FakeDav")
    }
}

const PRINCIPAL: &str = "/principals/ann%40example.org/";
const CALENDARS: &str = "/calendars/ann@example.org/";
const BOOKS: &str = "/addressbooks/ann@example.org/";
const OUTBOX: &str = "/calendars/ann@example.org/outbox/";
const INBOX: &str = "/calendars/ann@example.org/inbox/";

impl FakeDav {
    /// Starts one with an empty calendar `work` and an empty address book `people`, at `dav.example.org`. Every name of the
    /// certificate leads to it: `example.org`, `example.net`, and hosts at the providers of `tests/recorded.rs`.
    pub async fn start(manner: Manner) -> Self {
        let mut tasks = JoinSet::new();
        let names = Names::start(&mut tasks).await;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (acceptor, root) = net::certificate(&[
            "example.org",
            "*.example.org",
            "example.net",
            "*.example.net",
            "*.icloud.com",
            "*.fastmail.com",
            "*.calendar.yahoo.com",
        ]);
        let network = TestNetwork {
            dns: names.address,
            ports: HashMap::from([(443, port)]),
            root,
        };
        let state = Arc::new(Mutex::new(State {
            manner,
            shelves: BTreeMap::new(),
            clock: 0,
            requests: Vec::new(),
            rules: Vec::new(),
            told: Vec::new(),
            main: "work".to_owned(),
            says_main: true,
            password: PASSWORD.to_owned(),
            busy: HashMap::new(),
        }));
        let handler = Arc::clone(&state);
        tasks.spawn(net::serve(listener, acceptor, move |request| {
            handler
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .handle(&request)
        }));
        let fake = Self {
            state,
            names,
            network,
            _tasks: Arc::new(tasks),
        };
        for host in ["dav.example.org", "example.org"] {
            fake.names.host(host, [127, 0, 0, 1]);
        }
        fake.add_collection(Kind::Calendars, "work", "Work");
        fake.add_collection(Kind::Contacts, "people", "People");
        fake
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The network that leads to it.
    pub fn network(&self) -> TestNetwork {
        self.network.clone()
    }

    /// The name leads to this address; the server is at `127.0.0.1`.
    pub fn host(&self, name: &str, address: [u8; 4]) {
        self.names.host(name, address);
    }

    /// The domain names a server for `_caldavs` or `_carddavs`, and where to begin there.
    pub fn service_record(&self, name: &str, port: u16, host: &str, path: Option<&str>) {
        self.names.service(name, port, host);
        if let Some(path) = path {
            self.names.text(name, &format!("path={path}"));
        }
    }

    /// Its service, as the account has it.
    pub fn service(&self, kind: Kind) -> Service {
        Service::of_account(kind, "https://dav.example.org/dav/", true, Vec::new()).unwrap()
    }

    /// A client that is signed in to it.
    pub async fn client(&self, kind: Kind) -> Dav {
        self.client_with(self.service(kind), PASSWORD).await
    }

    /// A client for another service or with another password. It waits for nobody longer than five seconds.
    pub async fn client_with(&self, service: Service, password: &str) -> Dav {
        let limits = Limits {
            silence: Duration::from_secs(2),
            request: Duration::from_secs(5),
            patience: Duration::from_secs(3),
            ..Limits::default()
        };
        self.client_within(service, password, limits).await
    }

    /// A client that waits for an answer as long as my-mail does, for tests in which none is late: on a busy computer five
    /// seconds can pass before an answer comes.
    pub async fn patient_client(&self, kind: Kind) -> Dav {
        let limits = Limits {
            patience: Duration::from_secs(3),
            ..Limits::default()
        };
        self.client_within(self.service(kind), PASSWORD, limits)
            .await
    }

    async fn client_within(&self, service: Service, password: &str, limits: Limits) -> Dav {
        let credential = Credential::password(USER, password.into()).unwrap();
        Dav::for_tests(self.network(), service, credential, limits)
            .await
            .unwrap()
    }

    /// Changes how it behaves.
    pub fn behave(&self, change: impl FnOnce(&mut Manner)) {
        change(&mut self.state().manner);
    }

    /// Another password from now on.
    pub fn set_password(&self, password: &str) {
        password.clone_into(&mut self.state().password);
    }

    /// The next `times` requests with this method and this text in their path go wrong.
    pub fn fail(&self, method: &str, path: &str, fault: Fault, times: usize) {
        self.state().rules.push(Rule {
            method: method.to_owned(),
            path: path.to_owned(),
            fault,
            times,
            after: 0,
        });
    }

    /// The one request after the next `after` goes wrong, whatever it is.
    pub fn fail_after(&self, after: usize, fault: Fault) {
        self.state().rules.push(Rule {
            method: String::new(),
            path: String::new(),
            fault,
            times: 1,
            after,
        });
    }

    /// After the next `after` requests the connection is gone until [`FakeDav::recover`]: the first one that fails does so as
    /// `fault` says, and no later one arrives. A client that repeats what it reads notices this, and not a single failure.
    pub fn cut_after(&self, after: usize, fault: Fault) {
        self.fail_after(after, fault);
        self.state().rules.push(Rule {
            method: String::new(),
            path: String::new(),
            fault: Fault::LostRequest,
            times: usize::MAX,
            after,
        });
    }

    /// Nothing goes wrong any more.
    pub fn recover(&self) {
        self.state().rules.clear();
    }

    /// Adds a calendar or an address book.
    pub fn add_collection(&self, kind: Kind, name: &str, shown: &str) {
        let mut state = self.state();
        state.clock += 1;
        let clock = state.clock;
        let path = format!("{}{name}/", home(kind));
        state.shelves.insert(
            path,
            Shelf {
                kind,
                name: shown.to_owned(),
                colour: "#FF2968FF".to_owned(),
                privileges: vec!["all"],
                owner: None,
                is_subscribed: false,
                items: BTreeMap::new(),
                history: Vec::new(),
                oldest: clock,
                max_size: None,
            },
        );
    }

    /// Takes one away with all that is in it.
    pub fn remove_collection(&self, name: &str) {
        self.state()
            .shelves
            .retain(|path, _| !path.ends_with(&format!("/{name}/")));
    }

    /// Which calendar a scheduling server puts invitations into, at first `work`. It is never deleted; whether it is said which
    /// one it is, `is_said` says.
    pub fn set_main(&self, name: &str, is_said: bool) {
        let mut state = self.state();
        name.clone_into(&mut state.main);
        state.says_main = is_said;
    }

    /// What the user may do in one.
    pub fn set_privileges(&self, name: &str, privileges: &[&'static str]) {
        self.shelf(name, |shelf| privileges.clone_into(&mut shelf.privileges));
    }

    /// Whose one is, by the name in their principal's address: `ann@example.org` is the user. At first it is not said.
    pub fn set_owner(&self, name: &str, who: &str) {
        let owner = format!("/principals/{who}/");
        self.shelf(name, |shelf| shelf.owner = Some(owner));
    }

    /// One becomes a copy of a calendar elsewhere.
    pub fn subscribe(&self, name: &str) {
        self.shelf(name, |shelf| shelf.is_subscribed = true);
    }

    /// The largest thing one takes.
    pub fn set_max_size(&self, name: &str, size: u64) {
        self.shelf(name, |shelf| shelf.max_size = Some(size));
    }

    /// Marks it gave out before are no longer known.
    pub fn forget_marks(&self, name: &str) {
        let clock = {
            let mut state = self.state();
            state.clock += 1;
            state.clock
        };
        self.shelf(name, |shelf| shelf.oldest = clock);
    }

    fn shelf<T>(&self, name: &str, act: impl FnOnce(&mut Shelf) -> T) -> T {
        let mut state = self.state();
        let shelf = state
            .shelves
            .iter_mut()
            .find(|(path, _)| path.ends_with(&format!("/{name}/")))
            .map(|(_, shelf)| shelf)
            .expect("a collection with this name");
        act(shelf)
    }

    /// Somebody else saves something.
    pub fn put(&self, collection: &str, name: &str, text: impl Into<Vec<u8>>) {
        let mut state = self.state();
        state.clock += 1;
        let clock = state.clock;
        drop(state);
        self.shelf(collection, |shelf| {
            shelf.history.push((clock, name.to_owned()));
            shelf.items.insert(
                name.to_owned(),
                Kept {
                    text: text.into(),
                    version: clock,
                },
            );
        });
    }

    /// Somebody else deletes something.
    pub fn remove(&self, collection: &str, name: &str) {
        let mut state = self.state();
        state.clock += 1;
        let clock = state.clock;
        drop(state);
        self.shelf(collection, |shelf| {
            shelf.items.remove(name);
            shelf.history.push((clock, name.to_owned()));
        });
    }

    /// The names of what is there.
    pub fn names(&self, collection: &str) -> Vec<String> {
        self.shelf(collection, |shelf| shelf.items.keys().cloned().collect())
    }

    /// The text of something.
    pub fn text(&self, collection: &str, name: &str) -> Option<String> {
        self.shelf(collection, |shelf| {
            shelf
                .items
                .get(name)
                .map(|kept| String::from_utf8_lossy(&kept.text).into_owned())
        })
    }

    /// Somebody is busy then, as `20261215T090000Z/PT1H`.
    pub fn set_busy(&self, email: &str, times: &str) {
        self.state().busy.insert(email.to_owned(), times.to_owned());
    }

    /// Every request, in order.
    pub fn requests(&self) -> Vec<Request> {
        self.state().requests.clone()
    }

    /// How many requests had this method.
    pub fn count(&self, method: &str) -> usize {
        self.state()
            .requests
            .iter()
            .filter(|request| request.method == method)
            .count()
    }

    /// Forgets the requests.
    pub fn clear_requests(&self) {
        self.state().requests.clear();
    }

    /// Whom it told about a meeting, as `REQUEST ben@example.com`.
    pub fn told(&self) -> Vec<String> {
        self.state().told.clone()
    }
}

fn home(kind: Kind) -> &'static str {
    match kind {
        Kind::Calendars => CALENDARS,
        Kind::Contacts => BOOKS,
    }
}

fn decoded(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let pair = path.get(at + 1..at + 3).filter(|_| bytes[at] == b'%');
        if let Some(byte) = pair.and_then(|pair| u8::from_str_radix(pair, 16).ok()) {
            out.push(byte);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn plain(status: u16) -> Response {
    Response {
        status,
        ..Response::default()
    }
}

fn multistatus(inside: &str) -> Response {
    Response {
        status: 207,
        headers: vec![(
            "content-type".into(),
            "application/xml; charset=utf-8".into(),
        )],
        body: xml::document("D:multistatus", inside).into_bytes(),
        ..Response::default()
    }
}

fn error(status: u16, condition: &str) -> Response {
    Response {
        body: format!("<D:error {PREFIXES}>{condition}</D:error>").into_bytes(),
        ..plain(status)
    }
}

impl State {
    fn handle(&mut self, request: &Request) -> Option<Response> {
        self.requests.push(request.clone());
        let path = decoded(&request.path);
        let mut fault = None;
        for rule in &mut self.rules {
            let is_meant = rule.times > 0
                && (rule.method.is_empty() || rule.method == request.method)
                && path.contains(&rule.path);
            if !is_meant {
                continue;
            }
            if rule.after > 0 {
                rule.after -= 1;
                continue;
            }
            rule.times -= 1;
            fault = Some(rule.fault.clone());
            break;
        }
        match fault {
            None => Some(self.answer(request)),
            Some(Fault::LostRequest) => None,
            Some(Fault::LostAnswer) => {
                self.answer(request);
                None
            }
            Some(Fault::Cut(at)) => Some(Response {
                cut: Some(at),
                ..self.answer(request)
            }),
            Some(Fault::DoneBut(status)) => {
                self.answer(request);
                Some(plain(status))
            }
            Some(Fault::Late(wait)) => Some(Response {
                wait,
                ..self.answer(request)
            }),
            Some(Fault::Answer {
                status,
                headers,
                body,
            }) => Some(Response {
                status,
                headers,
                body,
                ..Response::default()
            }),
        }
    }

    /// `None` when the user is who they say.
    fn refuse(&self, request: &Request) -> Option<Response> {
        let basic = format!(
            "Basic {}",
            BASE64.encode(format!("{USER}:{}", self.password))
        );
        let given = request.header("authorization").unwrap_or_default();
        let is_signed_in = if self.manner.digest {
            self.is_digest_right(given, request)
        } else {
            given == basic
        };
        if is_signed_in {
            return None;
        }
        let ask = if self.manner.digest {
            "Digest realm=\"fake\", qop=\"auth\", nonce=\"abc\", opaque=\"o\""
        } else {
            "Basic realm=\"fake\""
        };
        Some(Response {
            headers: vec![("www-authenticate".into(), ask.into())],
            ..plain(401)
        })
    }

    fn is_digest_right(&self, given: &str, request: &Request) -> bool {
        use md5::{Digest as _, Md5};
        let part = |name: &str| {
            given.split(", ").find_map(|part| {
                let (known, value) = part.trim_start_matches("Digest ").split_once('=')?;
                (known == name).then(|| value.trim_matches('"').to_owned())
            })
        };
        let hash = |text: String| {
            Md5::digest(text)
                .iter()
                .fold(String::new(), |mut out, byte| {
                    let _ = write!(out, "{byte:02x}");
                    out
                })
        };
        let (Some(response), Some(count), Some(own)) =
            (part("response"), part("nc"), part("cnonce"))
        else {
            return false;
        };
        let secret = hash(format!("{USER}:fake:{}", self.password));
        let what = hash(format!("{}:{}", request.method, request.path));
        part("uri").as_deref() == Some(&*request.path)
            && response == hash(format!("{secret}:abc:{count}:{own}:auth:{what}"))
    }

    fn answer(&mut self, request: &Request) -> Response {
        let path = decoded(&request.path);
        if path.starts_with("/.well-known/") {
            return Response {
                headers: vec![("location".into(), "/dav/".into())],
                ..plain(301)
            };
        }
        if let Some(refusal) = self.refuse(request) {
            return refusal;
        }
        let mut parts = Vec::new();
        let root = xml::read(&request.body, |part| parts.push(part)).ok();
        match &*request.method {
            "OPTIONS" => {
                let mut can = "1, 3, extended-mkcol, calendar-access, addressbook".to_owned();
                if self.manner.schedules {
                    can += ", calendar-auto-schedule";
                }
                Response {
                    headers: vec![("DAV".into(), can)],
                    ..plain(200)
                }
            }
            "PROPFIND" => self.propfind(request, &path, &parts),
            "PROPPATCH" => self.proppatch(&path, &parts),
            "REPORT" => match root {
                Some(root) => self.report(&path, &root, &parts),
                None => plain(400),
            },
            "GET" => self.get(&path),
            "PUT" => self.put(request, &path),
            "DELETE" => self.delete(request, &path),
            "MOVE" => self.relocate(request, &path),
            "MKCALENDAR" | "MKCOL" => self.make(&request.method, &path, &parts),
            "POST" if path == decoded(OUTBOX) => self.free_busy(&request.body),
            _ => plain(405),
        }
    }

    fn version(&self, kept: &Kept, is_listed: bool) -> Option<String> {
        if !self.manner.has_versions {
            return None;
        }
        let mark = if self.manner.weak { "W/" } else { "" };
        let more = if is_listed && self.manner.lists_other_versions {
            "-l"
        } else {
            ""
        };
        Some(format!("{mark}\"{}{more}\"", kept.version))
    }

    fn item(&self, path: &str) -> Option<(&Shelf, &str, &Kept)> {
        let (at, name) = path.rsplit_once('/')?;
        let shelf = self.shelves.get(&format!("{at}/"))?;
        let (name, kept) = shelf.items.get_key_value(name)?;
        Some((shelf, name, kept))
    }

    /// Where invitations are put, if that is said.
    fn about_inbox(&self) -> String {
        if !self.says_main {
            return String::new();
        }
        format!(
            "<C:schedule-default-calendar-URL><D:href>{CALENDARS}{}/</D:href></C:schedule-default-calendar-URL>",
            self.main
        )
    }

    fn propfind(&self, request: &Request, path: &str, parts: &[Element]) -> Response {
        let wants = |space, name: &str| {
            parts
                .iter()
                .any(|part| part.is(Space::Dav, "prop") && part.has(space, name))
        };
        let home_host = self
            .manner
            .home_host
            .as_ref()
            .map(|host| format!("https://{host}"))
            .unwrap_or_default();
        if path == "/dav/" || path == decoded(PRINCIPAL) || path == "/" {
            if self.manner.is_mute {
                return multistatus(&reply(&request.path, "<D:resourcetype/>"));
            }
            let mut found = format!(
                "<D:current-user-principal><D:href>{PRINCIPAL}</D:href></D:current-user-principal>"
            );
            if path == decoded(PRINCIPAL) {
                if wants(Space::CalDav, "calendar-home-set") {
                    let _ = write!(
                        found,
                        "<C:calendar-home-set><D:href>{home_host}{CALENDARS}</D:href></C:calendar-home-set>\
                         <C:calendar-user-address-set><D:href>mailto:{USER}</D:href><D:href>{PRINCIPAL}</D:href>\
                         </C:calendar-user-address-set>"
                    );
                    if self.manner.schedules {
                        let _ = write!(
                            found,
                            "<C:schedule-outbox-URL><D:href>{OUTBOX}</D:href></C:schedule-outbox-URL>\
                             <C:schedule-inbox-URL><D:href>{INBOX}</D:href></C:schedule-inbox-URL>"
                        );
                    }
                }
                if wants(Space::CardDav, "addressbook-home-set") {
                    let _ = write!(
                        found,
                        "<A:addressbook-home-set><D:href>{home_host}{BOOKS}</D:href></A:addressbook-home-set>"
                    );
                }
            }
            return multistatus(&reply(&request.path, &found));
        }
        if path == INBOX && self.manner.schedules {
            return multistatus(&reply(&request.path, &self.about_inbox()));
        }
        let is_deep = request.header("depth") == Some("1");
        if [CALENDARS, BOOKS].contains(&path) {
            let mut inside = reply(
                &request.path,
                "<D:resourcetype><D:collection/></D:resourcetype>",
            );
            if self.manner.lists_nothing {
                return multistatus("");
            }
            for (at, shelf) in &self.shelves {
                if is_deep && at.starts_with(path) {
                    inside += &reply(at, &self.about(shelf));
                }
            }
            return multistatus(&inside);
        }
        if let Some(shelf) = self.shelves.get(path) {
            let mut inside = reply(&request.path, &self.about(shelf));
            if is_deep {
                if self.manner.lists_nothing {
                    return multistatus("");
                }
                for (name, kept) in &shelf.items {
                    if !self.manner.lists_only_itself && !self.manner.hides.contains(name) {
                        let version = self
                            .version(kept, true)
                            .map(|version| format!("<D:getetag>{}</D:getetag>", escape(&version)))
                            .unwrap_or_default();
                        inside += &reply(
                            &format!("{path}{name}"),
                            &format!("{version}<D:resourcetype/>"),
                        );
                    }
                }
            }
            return multistatus(&inside);
        }
        match self.item(path) {
            Some((_, _, kept)) => {
                let version = self
                    .version(kept, true)
                    .map(|version| format!("<D:getetag>{}</D:getetag>", escape(&version)))
                    .unwrap_or_default();
                multistatus(&reply(&request.path, &version))
            }
            None => plain(404),
        }
    }

    fn about(&self, shelf: &Shelf) -> String {
        let mut out = String::new();
        let (own, size) = match shelf.kind {
            Kind::Calendars => (
                format!(
                    "<D:resourcetype><D:collection/><C:calendar/>{}</D:resourcetype><I:calendar-color>{}</I:calendar-color>",
                    if shelf.is_subscribed {
                        "<S:subscribed/>"
                    } else {
                        ""
                    },
                    shelf.colour
                ),
                "C:max-resource-size",
            ),
            Kind::Contacts => (
                "<D:resourcetype><D:collection/><A:addressbook/></D:resourcetype>".to_owned(),
                "A:max-resource-size",
            ),
        };
        out += &own;
        let _ = write!(
            out,
            "<D:displayname>{}</D:displayname><D:current-user-privilege-set>",
            escape(&shelf.name)
        );
        for privilege in &shelf.privileges {
            let _ = write!(out, "<D:privilege><D:{privilege}/></D:privilege>");
        }
        out += "</D:current-user-privilege-set>";
        if let Some(owner) = &shelf.owner {
            let _ = write!(out, "<D:owner><D:href>{}</D:href></D:owner>", escape(owner));
        }
        if let Some(limit) = shelf.max_size {
            let _ = write!(out, "<{size}>{limit}</{size}>");
        }
        let last = shelf.history.last().map_or(shelf.oldest, |(at, _)| *at);
        if self.manner.syncs {
            let _ = write!(
                out,
                "<D:sync-token>http://fake/{}</D:sync-token>",
                last.max(shelf.oldest)
            );
        }
        if self.manner.has_ctag {
            let _ = write!(out, "<S:getctag>{last}</S:getctag>");
        }
        out
    }

    fn proppatch(&mut self, path: &str, parts: &[Element]) -> Response {
        let Some(shelf) = self.shelves.get_mut(path) else {
            return plain(404);
        };
        if shelf.privileges != ["all"] {
            return error(403, "<D:need-privileges/>");
        }
        for part in parts {
            for prop in part.all(Space::Dav, "prop") {
                look(shelf, prop);
            }
        }
        multistatus(&reply(path, "<D:displayname/><I:calendar-color/>"))
    }

    fn report(&self, path: &str, root: &Element, parts: &[Element]) -> Response {
        let Some(shelf) = self.shelves.get(path) else {
            return plain(404);
        };
        if root.is(Space::Dav, "sync-collection") {
            return self.changes(path, shelf, parts);
        }
        let wants_data = parts.iter().any(|part| {
            part.is(Space::Dav, "prop")
                && (part.has(Space::CalDav, "calendar-data")
                    || part.has(Space::CardDav, "address-data"))
        });
        let one = |name: &str, kept: &Kept| {
            let mut found = self
                .version(kept, true)
                .map(|version| format!("<D:getetag>{}</D:getetag>", escape(&version)))
                .unwrap_or_default()
                .into_bytes();
            if wants_data {
                let tag = match shelf.kind {
                    Kind::Calendars => "C:calendar-data",
                    Kind::Contacts => "A:address-data",
                };
                found.extend(format!("<{tag}><![CDATA[").bytes());
                found.extend(&kept.text);
                found.extend(format!("]]></{tag}>").bytes());
            }
            let around = reply(&format!("{path}{name}"), "\0");
            let (before, after) = around.split_once('\0').unwrap();
            [before.as_bytes(), &found, after.as_bytes()].concat()
        };
        let mut inside = Vec::new();
        if root.name().ends_with("-multiget") {
            if !self.manner.multiget {
                return error(403, "<D:supported-report/>");
            }
            for href in parts.iter().filter(|part| part.is(Space::Dav, "href")) {
                let href = href.words();
                let name = decoded(href.rsplit('/').next().unwrap());
                if wants_data && self.manner.poison.as_deref() == Some(&*name) {
                    return plain(500);
                }
                match shelf.items.get(&name) {
                    Some(kept) => inside.extend(one(&name, kept)),
                    None => inside.extend(
                        format!(
                            "<D:response><D:href>{}</D:href><D:status>HTTP/1.1 404 Not Found</D:status></D:response>",
                            escape(href)
                        )
                        .bytes(),
                    ),
                }
            }
        } else {
            // The question for a `UID`: the only text in it.
            fn text(element: &Element) -> String {
                let own = element.words().to_owned();
                element.children.iter().map(text).fold(own, |a, b| a + &b)
            }
            let uid: String = parts
                .iter()
                .filter(|part| part.name() == "filter")
                .map(text)
                .collect();
            for (name, kept) in &shelf.items {
                if String::from_utf8_lossy(&kept.text).contains(&uid) {
                    inside.extend(one(name, kept));
                }
            }
        }
        let around = multistatus("\0");
        let body = String::from_utf8(around.body.clone()).unwrap();
        let (before, after) = body.split_once('\0').unwrap();
        Response {
            body: [before.as_bytes(), &inside, after.as_bytes()].concat(),
            ..around
        }
    }

    fn changes(&self, path: &str, shelf: &Shelf, parts: &[Element]) -> Response {
        if !self.manner.syncs {
            return error(403, "<D:supported-report/>");
        }
        let token = parts
            .iter()
            .find(|part| part.is(Space::Dav, "sync-token"))
            .map(Element::words)
            .unwrap_or_default();
        let since: Option<u64> = token
            .strip_prefix("http://fake/")
            .and_then(|number| number.parse().ok());
        let Some(since) = since.filter(|since| *since >= shelf.oldest) else {
            return error(403, "<D:valid-sync-token/>");
        };
        let mut inside = String::new();
        let mut last = since;
        let mut seen = BTreeSet::new();
        let mut is_cut = false;
        for (at, name) in shelf.history.iter().filter(|(at, _)| *at > since) {
            if seen.len() >= self.manner.page && !seen.contains(name) {
                is_cut = true;
                break;
            }
            last = *at;
            seen.insert(name.clone());
        }
        for name in seen {
            let at = format!("{path}{name}");
            let about = match shelf.items.get(&name) {
                Some(kept) => reply(
                    &at,
                    &self
                        .version(kept, true)
                        .map(|version| format!("<D:getetag>{}</D:getetag>", escape(&version)))
                        .unwrap_or_default(),
                ),
                None => format!(
                    "<D:response><D:href>{}</D:href><D:status>HTTP/1.1 404 Not Found</D:status></D:response>",
                    escape(&at)
                ),
            };
            inside += &about;
        }
        if is_cut {
            let _ = write!(
                inside,
                "<D:response><D:href>{path}</D:href><D:status>HTTP/1.1 507 Insufficient Storage</D:status></D:response>"
            );
        }
        let _ = write!(
            inside,
            "<D:sync-token>http://fake/{}</D:sync-token>",
            last.max(shelf.oldest)
        );
        multistatus(&inside)
    }

    fn get(&self, path: &str) -> Response {
        let Some((shelf, name, kept)) = self.item(path) else {
            return plain(404);
        };
        if self.manner.poison.as_deref() == Some(name) {
            return plain(500);
        }
        let version = self.version(kept, false);
        let media_type = match shelf.kind {
            Kind::Calendars => "text/calendar; charset=utf-8",
            Kind::Contacts => "text/vcard; charset=utf-8",
        };
        Response {
            headers: version
                .map(|version| ("ETag".to_owned(), version))
                .into_iter()
                .chain([("content-type".to_owned(), media_type.to_owned())])
                .collect(),
            body: kept.text.clone(),
            ..plain(200)
        }
    }

    /// Whether the conditions of a request hold. A weak version never matches.
    fn holds(&self, request: &Request, kept: Option<&Kept>) -> bool {
        let version = kept.and_then(|kept| {
            self.manner
                .has_versions
                .then(|| format!("\"{}\"", kept.version))
        });
        match (request.header("if-match"), request.header("if-none-match")) {
            (Some(wanted), _) => version.as_deref() == Some(wanted),
            (_, Some("*")) => kept.is_none(),
            _ => true,
        }
    }

    fn put(&mut self, request: &Request, path: &str) -> Response {
        let Some((at, name)) = path.rsplit_once('/') else {
            return plain(405);
        };
        let at = format!("{at}/");
        let Some(shelf) = self.shelves.get(&at) else {
            return plain(409);
        };
        if name.is_empty() {
            return plain(405);
        }
        let old = shelf.items.get(name);
        if !self.holds(request, old) {
            return error(412, "<D:precondition-failed/>");
        }
        if !shelf.privileges.contains(&"all") {
            return error(403, "<D:need-privileges/>");
        }
        if shelf
            .max_size
            .is_some_and(|limit| request.body.len() as u64 > limit)
        {
            return error(403, "<C:max-resource-size/>");
        }
        let uid = line(&request.body, "UID:");
        if self.manner.unique
            && let Some((other, _)) = shelf.items.iter().find(|(other, kept)| {
                *other != name && line(&String::from_utf8_lossy(&kept.text), "UID:") == uid
            })
        {
            return error(
                409,
                &format!(
                    "<C:no-uid-conflict><D:href>{at}{}</D:href></C:no-uid-conflict>",
                    escape(other)
                ),
            );
        }
        let is_new = old.is_none();
        let before = old.map(|kept| String::from_utf8_lossy(&kept.text).into_owned());
        self.tell(before.as_deref(), Some(&request.body), false);
        let mut text: String = request
            .body
            .split_inclusive("\r\n")
            .filter(|line| !self.manner.drops.iter().any(|drop| line.starts_with(drop)))
            .map(|line| match line.strip_prefix("SUMMARY:") {
                Some(title) if title.trim_end().len() > self.manner.title_room => {
                    let title: String = title.chars().take(self.manner.title_room).collect();
                    format!("SUMMARY:{title}\r\n")
                }
                _ => line.to_owned(),
            })
            .collect();
        if self.manner.adds {
            text = text
                .replacen("UID:", "X-FAKE-SEEN:1\r\nUID:", 1)
                .replace("END:VEVENT", "X-FAKE:1\r\nEND:VEVENT");
        }
        let name = if is_new && self.manner.renames {
            format!("server-{name}")
        } else {
            name.to_owned()
        };
        self.clock += 1;
        let clock = self.clock;
        let shelf = self.shelves.get_mut(&at).unwrap();
        shelf.history.push((clock, name.clone()));
        shelf.items.insert(
            name.clone(),
            Kept {
                text: text.into_bytes(),
                version: clock,
            },
        );
        let mut headers = Vec::new();
        if is_new && self.manner.renames {
            headers.push(("location".to_owned(), format!("{at}{name}")));
        }
        Response {
            headers,
            ..plain(if is_new { 201 } else { 204 })
        }
    }

    fn delete(&mut self, request: &Request, path: &str) -> Response {
        if self.manner.schedules && path == format!("{CALENDARS}{}/", self.main) {
            return error(403, "<C:default-calendar-needed/>");
        }
        if self.shelves.remove(path).is_some() {
            return plain(204);
        }
        let Some((_, name, kept)) = self.item(path) else {
            return plain(404);
        };
        if !self.holds(request, Some(kept)) {
            return error(412, "<D:precondition-failed/>");
        }
        let (name, text) = (
            name.to_owned(),
            String::from_utf8_lossy(&kept.text).into_owned(),
        );
        self.tell(
            Some(&text),
            None,
            request.header("schedule-reply") == Some("F"),
        );
        self.clock += 1;
        let clock = self.clock;
        let at = &path[..path.len() - name.len()];
        let shelf = self.shelves.get_mut(at).unwrap();
        shelf.items.remove(&name);
        shelf.history.push((clock, name));
        plain(204)
    }

    fn relocate(&mut self, request: &Request, path: &str) -> Response {
        if !self.manner.moves {
            return plain(501);
        }
        let to = request.header("destination").unwrap_or_default();
        let to = url::Url::parse(to).map(|url| decoded(url.path())).unwrap();
        let Some((_, name, kept)) = self.item(path) else {
            return plain(404);
        };
        if !self.holds(request, Some(kept)) || self.item(&to).is_some() {
            return plain(412);
        }
        let (name, mut kept) = (name.to_owned(), kept.clone());
        self.clock += 1;
        let clock = self.clock;
        kept.version = clock;
        let (to_at, to_name) = to.rsplit_once('/').unwrap();
        let Some(target) = self.shelves.get_mut(&format!("{to_at}/")) else {
            return plain(409);
        };
        target.items.insert(to_name.to_owned(), kept);
        target.history.push((clock, to_name.to_owned()));
        let at = &path[..path.len() - name.len()];
        let shelf = self.shelves.get_mut(at).unwrap();
        shelf.items.remove(&name);
        shelf.history.push((clock, name));
        plain(201)
    }

    fn make(&mut self, method: &str, path: &str, parts: &[Element]) -> Response {
        if self.shelves.contains_key(path) {
            return error(405, "<D:resource-must-be-null/>");
        }
        self.clock += 1;
        let mut shelf = Shelf {
            kind: if method == "MKCOL" {
                Kind::Contacts
            } else {
                Kind::Calendars
            },
            name: String::new(),
            colour: "#000000".to_owned(),
            privileges: vec!["all"],
            owner: None,
            is_subscribed: false,
            items: BTreeMap::new(),
            history: Vec::new(),
            oldest: self.clock,
            max_size: None,
        };
        for prop in parts.iter().flat_map(|part| part.all(Space::Dav, "prop")) {
            look(&mut shelf, prop);
        }
        self.shelves.insert(path.to_owned(), shelf);
        plain(201)
    }

    /// Writes down whom a server with automatic scheduling tells (RFC 6638 3.2.1 and 3.2.2).
    fn tell(&mut self, before: Option<&str>, after: Option<&str>, is_silent: bool) {
        if !self.manner.schedules {
            return;
        }
        let read = |text: Option<&str>| text.and_then(|text| Calendar::read(text.as_bytes()).ok());
        let (before, after) = (read(before), read(after));
        let me = Address::mailbox(USER);
        let people = |calendar: &Option<Calendar>| -> BTreeMap<String, String> {
            calendar
                .iter()
                .flat_map(|calendar| &calendar.series)
                .flat_map(my_mail_ical::Series::events)
                .flat_map(|event| {
                    event
                        .component()
                        .all("ATTENDEE")
                        // As SabreDAV has it: every other word, `NONE` too, is not heeded.
                        .filter(|line| {
                            line.parameter("SCHEDULE-AGENT").as_deref() != Some("CLIENT")
                        })
                        .filter_map(|line| {
                            let address = Address::parse(line.value())?;
                            let answer = line
                                .parameter("PARTSTAT")
                                .map_or("NEEDS-ACTION".into(), Into::into);
                            Some((address.email()?, answer))
                        })
                        .collect::<Vec<_>>()
                })
                .collect()
        };
        let any = after.as_ref().or(before.as_ref());
        let Some(event) = any
            .and_then(|calendar| calendar.series.first())
            .and_then(|series| series.any())
        else {
            return;
        };
        let Some(organizer) = event.organizer() else {
            return;
        };
        let (old, new) = (people(&before), people(&after));
        if organizer.address.is_same(&me) {
            for address in new.keys().filter(|address| **address != USER) {
                self.told.push(format!("REQUEST {address}"));
            }
            for address in old
                .keys()
                .filter(|address| !new.contains_key(*address) && **address != USER)
            {
                self.told.push(format!("CANCEL {address}"));
            }
        } else if event.server_tells_the_organizer()
            && old.contains_key(USER)
            && old.get(USER) != new.get(USER)
            && !is_silent
        {
            self.told.push(format!(
                "REPLY {}",
                organizer.address.email().unwrap_or_default()
            ));
        }
    }

    fn free_busy(&self, body: &str) -> Response {
        let mut inside = String::new();
        for person in body
            .lines()
            .filter_map(|line| line.strip_prefix("ATTENDEE"))
        {
            let address = Address::parse(person.split_once(':').unwrap().1).unwrap();
            let email = address.email().unwrap_or_default();
            let (status, data) = match self.busy.get(&email.to_lowercase()) {
                Some(times) => (
                    "2.0;Success",
                    format!(
                        "<C:calendar-data>BEGIN:VCALENDAR\r\nBEGIN:VFREEBUSY\r\nATTENDEE:mailto:{email}\r\n\
                         DTSTART:20261201T000000Z\r\nDTEND:20270101T000000Z\r\nFREEBUSY:{times}\r\nEND:VFREEBUSY\r\n\
                         END:VCALENDAR\r\n</C:calendar-data>"
                    ),
                ),
                None => ("3.7;Invalid calendar user", String::new()),
            };
            let _ = write!(
                inside,
                "<C:response><C:recipient><D:href>mailto:{email}</D:href></C:recipient>\
                 <C:request-status>{status}</C:request-status>{data}</C:response>"
            );
        }
        Response {
            body: xml::document("C:schedule-response", &inside).into_bytes(),
            ..plain(200)
        }
    }
}

fn look(shelf: &mut Shelf, prop: &Element) {
    if let Some(name) = prop.child(Space::Dav, "displayname") {
        name.words().clone_into(&mut shelf.name);
    }
    if let Some(colour) = prop.child(Space::Apple, "calendar-color") {
        colour.words().clone_into(&mut shelf.colour);
    }
}

fn line<'a>(text: &'a str, start: &str) -> Option<&'a str> {
    text.lines().find_map(|line| line.strip_prefix(start))
}

fn reply(href: &str, found: &str) -> String {
    format!(
        "<D:response><D:href>{}</D:href><D:propstat><D:prop>{found}</D:prop><D:status>HTTP/1.1 200 OK</D:status>\
         </D:propstat></D:response>",
        escape(href)
    )
}
