//! The hub over a real store, with fake mailboxes (`wiremock`, on this computer) and a fake
//! desktop.

use std::collections::HashMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use my_mail_auth::AccessToken;
use my_mail_google::fake::FakeGoogle;
use my_mail_graph::{
    AccessTokens, GraphConfig, GraphEndpoint, RetryPolicy, TokenProblem, TokenUnavailable,
};
use my_mail_model::{
    AccountId, AppRegistration, ClaimedAddress, Classification, ConversationKey, DavServer,
    DeltaCursor, DisplayName, FlagStatus, FolderId, FolderName, FolderRole, IdentityKey,
    Importance, Mailbox as Person, MeetingMessage, NewAccount, Preview, RemoteFolder,
    RemoteMessage, Subject, Timestamp,
};
use my_mail_provider::gmail::AnyTokens;
use my_mail_sanitize::RemoteContent;
use my_mail_store::{
    FolderChange, FolderPage, InvitationAnswer, MessageChange, MessagePage, PendingAnswer,
};
use serde_json::{Value, json};
use tokio::task::JoinHandle;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate, matchers};

use super::*;
use crate::calendar;
use crate::calendar::clients::{CalendarsAt, NoCalendars};
use crate::mail::At;
use crate::protection::OnlyMarks;
use crate::search::tests::Spot;
use crate::test_files::{assert_no_program, is_read_only};
use crate::test_server::own_server;
use crate::{Events, MarkRead};

const PATIENCE: Duration = Duration::from_secs(20);
const PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0,
    8, 0, 0, 0, 8, 8, 6, 0, 0, 0, 0, 0, 0, 0,
];

// ----- The mailbox -----

mod by_mail;
mod from_file;
mod in_calendar;
mod protected;

/// What the fake Graph answers, by method and the path after `/v1.0/me`. Everything else is a 404.
#[derive(Default)]
struct Served {
    answers: HashMap<(String, String), ResponseTemplate>,
    asked: Vec<(String, Value)>,
}

#[derive(Clone, Default)]
pub(crate) struct Fake(Arc<Mutex<Served>>);

impl Respond for Fake {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let path = request.url.path().trim_start_matches("/v1.0/me");
        let path = path.replace("%24", "$").replace("%3D", "=");
        let method = request.method.to_string();
        let mut served = self.0.lock().unwrap();
        let body = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        served.asked.push((format!("{method} {path}"), body));
        // A message that is there has a list of attachments, an empty one when nothing else is said.
        let of_message = path.strip_suffix("/attachments").map(str::to_owned);
        let answer = served.answers.get(&(method.clone(), path)).cloned();
        answer.unwrap_or_else(|| {
            let message = of_message.map(|message| (method, message));
            if message.is_some_and(|message| served.answers.contains_key(&message)) {
                return ResponseTemplate::new(200).set_body_json(json!({ "value": [] }));
            }
            error(404, "ErrorItemNotFound")
        })
    }
}

impl Fake {
    pub(crate) fn serve(&self, method: &str, path: &str, answer: ResponseTemplate) {
        let key = (method.to_owned(), path.to_owned());
        self.0.lock().unwrap().answers.insert(key, answer);
    }

    pub(crate) fn json(&self, path: &str, answer: &Value) {
        self.serve(
            "GET",
            path,
            ResponseTemplate::new(200).set_body_json(answer),
        );
    }

    pub(crate) fn html(&self, id: &str, html: &str) {
        self.json(&format!("/messages/{id}"), &html_body(html));
    }

    pub(crate) fn files(&self, id: &str, files: &Value) {
        self.json(
            &format!("/messages/{id}/attachments"),
            &json!({ "value": files }),
        );
    }

    pub(crate) fn content(&self, id: &str, file: &str, bytes: &[u8]) {
        let path = format!("/messages/{id}/attachments/{file}/$value");
        self.serve("GET", &path, bytes_answer(bytes));
    }

    pub(crate) fn asked(&self, wanted: &str) -> usize {
        let served = self.0.lock().unwrap();
        served
            .asked
            .iter()
            .filter(|(asked, _)| asked == wanted)
            .count()
    }

    pub(crate) fn sent(&self, wanted: &str) -> Vec<Value> {
        let served = self.0.lock().unwrap();
        let sent = served.asked.iter().filter(|(asked, _)| asked == wanted);
        sent.map(|(_, body)| body.clone()).collect()
    }
}

pub(crate) fn bytes_answer(bytes: &[u8]) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(bytes.to_vec(), "application/octet-stream")
}

pub(crate) fn error(status: u16, code: &str) -> ResponseTemplate {
    ResponseTemplate::new(status)
        .set_body_json(json!({"error": {"code": code, "message": "Synthetic."}}))
}

pub(crate) fn html_body(html: &str) -> Value {
    json!({
        "id": "x", "hasAttachments": false, "webLink": "https://outlook.example.com/x",
        "body": {"contentType": "html", "content": html},
        "bccRecipients": [], "replyTo": [],
        "internetMessageHeaders": [{"name": "Content-Type", "value": "text/html"}],
    })
}

pub(crate) fn file(id: &str, name: &str, size: usize) -> Value {
    json!({
        "@odata.type": "#microsoft.graph.fileAttachment", "id": id, "name": name,
        "contentType": "application/octet-stream", "size": size, "isInline": false,
        "contentId": null,
    })
}

fn inline(id: &str, content_id: &str) -> Value {
    let mut file = file(id, "logo.png", PNG.len());
    file["isInline"] = json!(true);
    file["contentId"] = json!(content_id);
    file
}

/// A mailbox's token source, which can be told to fail and notes when its sign-in is refused.
#[derive(Clone, Default)]
pub(crate) struct Tokens {
    problem: Arc<Mutex<Option<TokenProblem>>>,
    refused: Arc<Mutex<u32>>,
    /// The mail server the mail is at; Microsoft without one.
    server: Option<Spot>,
    /// The calendars' server; Microsoft without one.
    dav: Option<my_mail_dav::Dav>,
    /// They are at Google.
    google: Option<Arc<FakeGoogle>>,
}

impl Tokens {
    pub(crate) fn problem(&self, problem: Option<TokenProblem>) {
        *self.problem.lock().unwrap() = problem;
    }
}

impl AccessTokens for Tokens {
    fn access_token(&self) -> impl Future<Output = Result<AccessToken, TokenUnavailable>> + Send {
        let problem = *self.problem.lock().unwrap();
        std::future::ready(match problem {
            Some(problem) => Err(TokenUnavailable::bare(problem)),
            None => Ok(AccessToken::new(
                "fake-token".to_owned(),
                SystemTime::now() + Duration::from_secs(3600),
            )),
        })
    }

    fn reject(&self, _refused: &AccessToken) -> impl Future<Output = ()> + Send {
        std::future::ready(())
    }
}

impl Mailbox for Tokens {
    fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.problem, &other.problem)
    }

    fn refused(&self, _claims: Option<String>) {
        *self.refused.lock().unwrap() += 1;
    }

    fn at(&self) -> At {
        self.server.as_ref().map_or(At::Microsoft, Spot::at)
    }

    fn calendars_at(
        &self,
        _server: Option<&DavServer>,
    ) -> impl Future<Output = Result<CalendarsAt, NoCalendars>> + Send {
        std::future::ready(Ok(match (&self.dav, &self.google) {
            (Some(client), _) => CalendarsAt::Server(Box::new(client.clone())),
            (None, Some(fake)) => CalendarsAt::Google(
                Box::new(fake.calendar_config()),
                AnyTokens::new(fake.tokens()),
            ),
            (None, None) => CalendarsAt::Microsoft,
        }))
    }
}

/// A file as an application gets it: its name, its bytes, and whether it can only read them.
type OpenedFile = (String, Vec<u8>, bool);

/// What the desktop was asked to open.
#[derive(Clone, Default)]
pub(crate) struct Desk {
    pub(crate) links: Arc<Mutex<Vec<String>>>,
    files: Arc<Mutex<Vec<OpenedFile>>>,
    pub(crate) refuses: Arc<Mutex<Option<u32>>>,
}

impl Desk {
    fn answer(&self) -> Result<(), BrowserError> {
        match *self.refuses.lock().unwrap() {
            Some(code) => Err(BrowserError::Refused(code)),
            None => Ok(()),
        }
    }
}

#[allow(clippy::unused_async_trait_impl)] // The real one waits for the portal.
impl Desktop for Desk {
    async fn open_link(&self, url: String, _window: ParentWindow) -> Result<(), BrowserError> {
        self.links.lock().unwrap().push(url);
        self.answer()
    }

    async fn open_file(
        &self,
        path: &Path,
        mut file: File,
        _window: ParentWindow,
    ) -> Result<(), BrowserError> {
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        let read_only = is_read_only(&file.metadata().unwrap().permissions());
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).unwrap();
        self.files.lock().unwrap().push((name, bytes, read_only));
        self.answer()
    }
}

// ----- The bench -----

struct Bench {
    fake: Fake,
    server: MockServer,
    /// The hub's, new with every start.
    clients: Clients<Tokens>,
    store: Store,
    mailboxes: watch::Sender<Mailboxes<Tokens>>,
    network: watch::Sender<Connectivity>,
    settings: watch::Sender<Settings>,
    desk: Desk,
    locks: Locks,
    inputs: mpsc::UnboundedSender<Input>,
    events: Events,
    hub: JoinHandle<()>,
    inbox: FolderId,
    panes: u64,
    clock: i64,
    config: ReadingConfig,
    /// What looks at signed and encrypted messages, if there is anything.
    opens: Option<Arc<protected::FakeOpens>>,
    /// Where the changes of the calendars go, if there are any.
    calendar: Option<mpsc::UnboundedSender<calendar::Input>>,
    /// Who is marked "Always encrypt", as the calendars hear it.
    marks: Option<Arc<OnlyMarks>>,
    key_news: watch::Sender<u64>,
    dir: tempfile::TempDir,
}

fn quick(dir: &Path) -> ReadingConfig {
    ReadingConfig {
        cache_directory: Some(dir.join("cache")),
        answer_delay: Duration::from_millis(300),
        seen_after: Duration::from_millis(50),
        retry_after: Duration::from_millis(100),
        // Longer than any test: how fast this computer is decides nothing.
        pictures_patience: PATIENCE,
        quit_patience: PATIENCE,
    }
}

pub(crate) fn graph(server: &MockServer) -> GraphConfig {
    let base = url::Url::parse(&format!("{}/v1.0", server.uri())).unwrap();
    GraphConfig::default()
        .with_endpoint(GraphEndpoint::at(base).unwrap())
        .with_retry(RetryPolicy::new(
            1,
            Duration::from_millis(5),
            Duration::from_millis(50),
        ))
}

impl Bench {
    async fn new() -> Self {
        Self::with(|_| {}).await
    }

    async fn with(change: impl FnOnce(&mut ReadingConfig)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("data")).await.unwrap();
        let first = add_account(&store, 1).await;
        Self::over((dir, store, first), change).await
    }

    /// With this account in this store.
    async fn over(
        (dir, store, first): (tempfile::TempDir, Store, AccountId),
        change: impl FnOnce(&mut ReadingConfig),
    ) -> Self {
        let fake = Fake::default();
        let server = own_server().await;
        Mock::given(matchers::any())
            .respond_with(fake.clone())
            .mount(&server)
            .await;
        let inbox = add_folder(&store, first, "inbox", FolderRole::Inbox).await;
        let mut config = quick(dir.path());
        change(&mut config);
        let mailboxes = watch::Sender::new(vec![(first, Tokens::default())]);
        let network = watch::Sender::new(Connectivity::Unknown);
        let desk = Desk::default();
        let settings = watch::Sender::new(Settings::default());
        let locks = Locks::default();
        let follow = (&mailboxes, &network, &settings);
        let key_news = watch::Sender::default();
        let clients = Clients::new(graph(&server), store.clone());
        let (inputs, events, hub) = start(
            &config,
            &store,
            &clients,
            follow,
            desk.clone(),
            (locks.clone(), None, None),
            (None, &key_news),
        );
        Self {
            fake,
            server,
            clients,
            store,
            mailboxes,
            network,
            settings,
            desk,
            locks,
            inputs,
            events,
            hub,
            inbox,
            panes: 0,
            clock: Timestamp::now().unix_millis() - 1_000_000,
            config,
            opens: None,
            calendar: None,
            marks: None,
            key_news,
            dir,
        }
    }

    /// Stops the hub and starts another over the same store.
    async fn restart(&mut self) {
        self.stop().await;
        self.restart_after_stop();
    }

    fn restart_after_stop(&mut self) {
        self.clients = Clients::new(graph(&self.server), self.store.clone());
        let (inputs, events, hub) = start(
            &self.config,
            &self.store,
            &self.clients,
            (&self.mailboxes, &self.network, &self.settings),
            self.desk.clone(),
            (
                self.locks.clone(),
                self.calendar.clone(),
                self.marks.clone(),
            ),
            (self.opens.clone(), &self.key_news),
        );
        (self.inputs, self.events, self.hub) = (inputs, events, hub);
    }

    async fn stop(&mut self) {
        let (reply, done) = oneshot::channel();
        self.inputs.send(Input::Shutdown(reply)).unwrap();
        tokio::time::timeout(PATIENCE * 2, done)
            .await
            .expect("the hub stops in time")
            .unwrap();
        (&mut self.hub).await.unwrap();
    }

    fn account(&self) -> AccountId {
        self.mailboxes.borrow()[0].0
    }

    fn tokens(&self) -> Tokens {
        self.mailboxes.borrow()[0].1.clone()
    }

    /// Adds or changes a message; every new one is a second younger.
    async fn message(&mut self, id: &str, change: impl FnOnce(&mut RemoteMessage)) -> MessageId {
        self.clock += 1000;
        let mut message = remote(id, self.clock);
        change(&mut message);
        put(&self.store, self.inbox, message).await
    }

    fn send(&self, command: ReadingCommand) {
        self.inputs.send(Input::Command(command)).unwrap();
    }

    fn open_target(&mut self, target: ReadingTarget) -> PaneId {
        self.panes += 1;
        let pane = PaneId(self.panes);
        self.send(ReadingCommand::Open { pane, target });
        pane
    }

    fn open(&mut self, id: MessageId) -> PaneId {
        self.open_target(ReadingTarget::Message(id))
    }

    async fn event(&mut self) -> ReadingEvent {
        let event = tokio::time::timeout(PATIENCE, self.events.recv());
        match event.await.expect("an event in time").unwrap() {
            Event::Reading(event) => event,
            other => panic!("{other:?}"),
        }
    }

    /// The first thing `wanted` finds in what is told from now on. It has a time limit of its own:
    /// what is tried again and again is told each time, and [`event`](Self::event) never waits long.
    #[track_caller]
    fn find<T>(&mut self, wanted: impl Fn(ReadingEvent) -> Option<T>) -> impl Future<Output = T> {
        let asked_at = std::panic::Location::caller();
        async move {
            let mut told = Vec::new();
            let search = async {
                loop {
                    let event = self.event().await;
                    told.push(event.kind());
                    if let Some(found) = wanted(event) {
                        break found;
                    }
                }
            };
            let found = tokio::time::timeout(PATIENCE, search).await;
            found.unwrap_or_else(|_| panic!("not told, asked at {asked_at}; instead: {told:?}"))
        }
    }

    /// Waits until the server was asked for `wanted`.
    async fn until_asked(&self, wanted: &str) {
        let asked = async {
            while self.fake.asked(wanted) == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let asked = tokio::time::timeout(PATIENCE, asked).await;
        asked.unwrap_or_else(|_| panic!("the server was never asked for {wanted}"));
    }

    /// The next body of `id` that is not just on its way.
    async fn body(&mut self, id: MessageId) -> BodyState {
        self.find(|event| match event {
            ReadingEvent::Body { message, body, .. }
                if message == id && body != BodyState::Loading =>
            {
                Some(body)
            }
            _ => None,
        })
        .await
    }

    async fn html(&mut self, id: MessageId) -> HtmlBody {
        match self.body(id).await {
            BodyState::Html(html) => html,
            other => panic!("{other:?}"),
        }
    }

    async fn shown(&mut self) -> Shown {
        self.find(|event| match event {
            ReadingEvent::Shown(shown) => Some(shown),
            _ => None,
        })
        .await
    }

    async fn attachments(&mut self) -> Attachments {
        self.find(|event| match event {
            ReadingEvent::Attachments { attachments, .. } => Some(attachments),
            _ => None,
        })
        .await
    }

    /// How a file ends up.
    async fn file(&mut self) -> FileState {
        self.find(|event| match event {
            ReadingEvent::File { state, .. } if !matches!(state, FileState::Downloading { .. }) => {
                Some(state)
            }
            _ => None,
        })
        .await
    }

    async fn saved(&mut self) -> Result<PathBuf, FileProblem> {
        self.find(|event| match event {
            ReadingEvent::MessageSaved { result, .. } => Some(result),
            _ => None,
        })
        .await
    }

    async fn source(&mut self) -> (u64, Result<MessageSource, Problem>) {
        self.find(|event| match event {
            ReadingEvent::Source { request, result } => Some((request, result)),
            _ => None,
        })
        .await
    }

    async fn card(&mut self, wanted: impl Fn(&Invitation) -> bool) -> Invitation {
        self.find(|event| match event {
            ReadingEvent::Invitation { invitation, .. } if wanted(&invitation) => Some(*invitation),
            _ => None,
        })
        .await
    }

    /// Nothing more is told for a while, but for what `but` allows.
    async fn quiet(&mut self, but: impl Fn(&ReadingEvent) -> bool) {
        let pause = Duration::from_millis(300);
        while let Ok(event) = tokio::time::timeout(pause, self.events.recv()).await {
            match event {
                Some(Event::Reading(event)) if but(&event) => {}
                other => panic!("expected silence, got {other:?}"),
            }
        }
    }
}

type Running = (mpsc::UnboundedSender<Input>, Events, JoinHandle<()>);

fn start(
    config: &ReadingConfig,
    store: &Store,
    clients: &Clients<Tokens>,
    (mailboxes, network, settings): (
        &watch::Sender<Mailboxes<Tokens>>,
        &watch::Sender<Connectivity>,
        &watch::Sender<Settings>,
    ),
    desktop: Desk,
    (locks, calendar, marks): (
        Locks,
        Option<mpsc::UnboundedSender<calendar::Input>>,
        Option<Arc<OnlyMarks>>,
    ),
    (opens, key_news): (Option<Arc<protected::FakeOpens>>, &watch::Sender<u64>),
) -> Running {
    let (tx, rx) = mpsc::unbounded_channel();
    let opened = super::open(Parts {
        config: config.clone(),
        store: store.clone(),
        clients: clients.clone(),
        mailboxes: mailboxes.subscribe(),
        network: network.subscribe(),
        settings: settings.subscribe(),
        desktop,
        waited_for: watch::Sender::default(),
        locks,
        protection: opens.map(|opens| opens as _),
        key_news: Some(key_news.subscribe()),
        from_files: FromFiles::default(),
        calendars: calendar.map(|hub| {
            let protects = marks.map(|marks| marks as _);
            Calendars::new(
                store.clone(),
                clients.clone(),
                hub,
                settings.subscribe(),
                protects,
            )
        }),
        events: EventSink::new(tx),
    });
    (opened.inputs, Events::new(rx), tokio::spawn(opened.run))
}

pub(crate) async fn add_account(store: &Store, n: u8) -> AccountId {
    add_account_of(store, n, "00000000-0000-4000-8000-0000000000aa").await
}

async fn add_account_of(store: &Store, n: u8, tenant: &str) -> AccountId {
    let new = NewAccount::microsoft(
        IdentityKey {
            tenant_id: tenant.parse().unwrap(),
            object_id: format!("00000000-0000-4000-8000-0000000000{n:02x}")
                .parse()
                .unwrap(),
        },
        format!("me{n}@example.com").parse().unwrap(),
        DisplayName::new("Test Person"),
        AppRegistration::MyMail,
    );
    store.add_account(new).await.unwrap().id
}

pub(crate) async fn add_folder(
    store: &Store,
    account: AccountId,
    name: &str,
    role: FolderRole,
) -> FolderId {
    let page = FolderPage {
        changes: vec![FolderChange::Upsert(RemoteFolder {
            server_id: name.parse().unwrap(),
            parent: None,
            name: FolderName::new(name),
            role,
            unread: 0,
            total: 0,
            hidden: false,
        })],
        cursor: DeltaCursor::Next("folders".parse().unwrap()),
    };
    store.apply_folder_page(account, page).await.unwrap().added[0]
}

fn person(name: &str, address: &str) -> Person {
    Person {
        name: DisplayName::new(name),
        address: ClaimedAddress::new(address),
    }
}

pub(crate) fn remote(id: &str, received: i64) -> RemoteMessage {
    RemoteMessage {
        server_id: id.parse().unwrap(),
        conversation: None,
        from: Some(person("Priya Raman", "priya@example.com")),
        sender: None,
        to: vec![person("Me", "me1@example.com")],
        cc: Vec::new(),
        subject: Subject::new("Plans"),
        preview: Preview::new("Preview"),
        received_at: Timestamp::from_unix_millis(received),
        sent_at: None,
        read: true,
        draft: false,
        flag: FlagStatus::NotFlagged,
        flag_dates: None,
        categories: Vec::new(),
        importance: Importance::Normal,
        has_attachments: false,
        meeting: None,
        classification: Classification::Focused,
        size: None,
        protection: None,
    }
}

async fn apply(store: &Store, folder: FolderId, change: MessageChange) -> Vec<MessageId> {
    let page = MessagePage {
        changes: vec![change],
        cursor: DeltaCursor::Done("delta".parse().unwrap()),
    };
    let applied = store.apply_message_page(folder, page).await.unwrap();
    [applied.added, applied.changed].concat()
}

pub(crate) async fn put(store: &Store, folder: FolderId, message: RemoteMessage) -> MessageId {
    apply(store, folder, MessageChange::Upsert(message)).await[0]
}

// ----- Bodies -----

#[tokio::test]
async fn a_message_is_fetched_once_and_then_opens_without_the_server() {
    let mut bench = Bench::new().await;
    bench.fake.html("m", "<p>Hello <script>x()</script></p>");
    let id = bench.message("m", |_| {}).await;
    let pane = bench.open(id);
    let shown = bench.shown().await;
    assert_eq!(
        (shown.pane, shown.total, shown.messages.len()),
        (pane, 1, 1)
    );
    assert!(shown.messages[0].open);
    assert_eq!(shown.messages[0].own, ["me1@example.com"]);
    let loading = bench.event().await;
    assert!(matches!(
        loading,
        ReadingEvent::Body {
            body: BodyState::Loading,
            ..
        }
    ));
    let html = bench.html(id).await;
    assert!(html.message.body().contains("Hello") && !html.message.body().contains("script"));
    assert_eq!(html.pictures, RemotePictures::None);
    bench.restart().await;
    bench.tokens().problem(Some(TokenProblem::Offline));
    bench.open(id);
    assert_eq!(bench.html(id).await, html);
    assert_eq!(bench.fake.asked("GET /messages/m"), 1);
}

#[tokio::test]
async fn plain_text_has_its_quotes_and_links() {
    let mut bench = Bench::new().await;
    let mut plain = html_body("unused");
    plain["body"] = json!({"contentType": "text", "content": "See www.example.com\r\n> yes"});
    bench.fake.json("/messages/m", &plain);
    let id = bench.message("m", |_| {}).await;
    bench.open(id);
    let BodyState::Text(text) = bench.body(id).await else {
        panic!("not text");
    };
    assert_eq!(text.text, "See www.example.com\nyes");
    assert_eq!((text.quotes.len(), text.links.len()), (1, 1));
}

/// A view of text would keep the window from answering while it lays out a word of a megabyte.
#[tokio::test]
async fn a_text_that_is_too_much_for_a_view_of_text_is_a_page() {
    let mut bench = Bench::new().await;
    let mut plain = html_body("unused");
    let content = format!("See www.example.com {}", "x".repeat(1_000_000));
    plain["body"] = json!({"contentType": "text", "content": content});
    bench.fake.json("/messages/m", &plain);
    let id = bench.message("m", |_| {}).await;
    bench.open(id);
    let BodyState::Html(html) = bench.body(id).await else {
        panic!("not a page");
    };
    assert!(html.message.body().len() > 1_000_000);
    assert_eq!(html.message.report().links.len(), 1);
    assert_eq!(html.pictures, RemotePictures::None);
}

/// Letters that draw can make a box that looks like ours: such a text goes on paper, like a message with markup.
#[tokio::test]
async fn a_text_that_draws_is_a_page_on_paper() {
    let mut bench = Bench::new().await;
    for (name, content, draws) in [
        (
            "frame",
            "\u{256d}\u{2500}\u{256e}\r\n> \u{2502}Show once\u{2502}",
            true,
        ),
        ("signs", "- one | two\r\n_____\r\n\u{2022} three", false),
    ] {
        let mut plain = html_body("unused");
        plain["body"] = json!({"contentType": "text", "content": content});
        bench.fake.json(&format!("/messages/{name}"), &plain);
        let id = bench.message(name, |_| {}).await;
        bench.open(id);
        match bench.body(id).await {
            BodyState::Html(html) => {
                assert!(draws && html.message.report().wants_paper(), "{name}");
                assert!(html.message.body().contains("\u{2502}Show once\u{2502}"));
            }
            BodyState::Text(_) => assert!(!draws, "{name}"),
            other => panic!("{name}: {other:?}"),
        }
    }
}

/// Only a 404 says that the message went away between the two answers. After any other failure its
/// text shows, with the reason why its files do not.
#[tokio::test]
async fn a_list_of_files_that_cannot_be_had_does_not_hide_the_text() {
    let mut bench = Bench::new().await;
    bench.fake.html("m", "hello");
    let list = "/messages/m/attachments";
    let denied = error(403, "ErrorAccessDenied");
    bench.fake.serve("GET", list, denied);
    let id = bench.message("m", |_| {}).await;
    bench.open(id);
    let files = bench.attachments().await;
    assert_eq!(
        files.problem.map(|problem| problem.reason),
        Some(ProblemReason::NotAllowed)
    );
    bench.html(id).await;
    let gone = error(404, "ErrorItemNotFound");
    bench.fake.serve("GET", list, gone);
    bench.open(id);
    assert_eq!(bench.body(id).await, BodyState::Gone);
    bench.quiet(|_| false).await;
}

#[tokio::test]
async fn every_failure_has_its_reason_and_trying_again_helps() {
    let mut bench = Bench::with(|config| config.retry_after = Duration::from_hours(1)).await;
    let id = bench.message("m", |_| {}).await;
    let tokens = bench.tokens();
    let pane = bench.open(id);
    assert_eq!(bench.body(id).await, BodyState::Gone, "a 404");
    for (answer, reason) in [
        (error(403, "ErrorAccessDenied"), ProblemReason::NotAllowed),
        (
            error(404, "MailboxNotEnabledForRESTAPI"),
            ProblemReason::MailboxUnavailable,
        ),
        (error(503, "ServiceUnavailable"), ProblemReason::NoAnswer),
        (error(429, "TooManyRequests"), ProblemReason::Busy),
        (
            error(401, "InvalidAuthenticationToken"),
            ProblemReason::SignInAgain,
        ),
        (
            ResponseTemplate::new(200).set_body_string("no"),
            ProblemReason::Unexpected,
        ),
    ] {
        bench.fake.serve("GET", "/messages/m", answer);
        bench.send(ReadingCommand::TryAgain { pane, message: id });
        match bench.body(id).await {
            BodyState::Error(problem) => {
                assert_eq!(problem.reason, reason);
                assert!(!problem.details.is_empty() && !problem.details.contains("fake-token"));
            }
            other => panic!("{reason:?}: {other:?}"),
        }
    }
    assert_eq!(*tokens.refused.lock().unwrap(), 1);
    tokens.problem(Some(TokenProblem::KeyringLocked));
    bench.send(ReadingCommand::TryAgain { pane, message: id });
    let locked =
        |body| matches!(body, BodyState::Error(p) if p.reason == ProblemReason::KeyringLocked);
    assert!(locked(bench.body(id).await));
    tokens.problem(None);
    bench.fake.html("m", "back");
    bench.send(ReadingCommand::TryAgain { pane, message: id });
    bench.html(id).await;
}

#[tokio::test]
async fn offline_it_waits_and_loads_when_the_connection_is_back() {
    let mut bench = Bench::with(|config| config.retry_after = Duration::from_hours(1)).await;
    bench.fake.html("m", "hello");
    let id = bench.message("m", |_| {}).await;
    bench.tokens().problem(Some(TokenProblem::Offline));
    bench.open(id);
    assert_eq!(bench.body(id).await, BodyState::Offline);
    bench.tokens().problem(None);
    bench.network.send_replace(Connectivity::Online);
    bench.html(id).await;

    // Where the system does not say whether there is a connection, time does.
    let mut bench = Bench::new().await;
    bench.fake.html("m", "hello");
    let id = bench.message("m", |_| {}).await;
    bench.tokens().problem(Some(TokenProblem::Offline));
    bench.open(id);
    assert_eq!(bench.body(id).await, BodyState::Offline);
    bench.tokens().problem(None);
    bench.html(id).await;
}

#[tokio::test]
async fn signing_in_again_loads_what_failed() {
    let mut bench = Bench::new().await;
    bench.fake.html("m", "hello");
    let id = bench.message("m", |_| {}).await;
    bench.tokens().problem(Some(TokenProblem::SignInAgain));
    bench.open(id);
    assert!(matches!(bench.body(id).await, BodyState::Error(_)));
    let account = bench.account();
    bench
        .mailboxes
        .send_replace(vec![(account, Tokens::default())]);
    bench.html(id).await;
}

#[tokio::test]
async fn what_was_left_meanwhile_is_not_told() {
    let mut bench = Bench::new().await;
    let slow = ResponseTemplate::new(200).set_body_json(html_body("slow"));
    let slow = slow.set_delay(Duration::from_millis(200));
    bench.fake.serve("GET", "/messages/slow", slow);
    bench.fake.html("fast", "fast");
    let first = bench.message("slow", |_| {}).await;
    let second = bench.message("fast", |_| {}).await;
    let left = bench.open(first);
    let pane = bench.open(second);
    loop {
        match bench.event().await {
            ReadingEvent::Body {
                pane: at,
                body: BodyState::Html(_),
                ..
            } => {
                assert_eq!(at, pane);
                break;
            }
            ReadingEvent::Body { pane: at, .. } => assert!(at == left || at == pane),
            _ => {}
        }
    }
    for command in [
        ReadingCommand::TryAgain {
            pane: left,
            message: first,
        },
        ReadingCommand::ShowPictures {
            pane: left,
            message: first,
        },
        ReadingCommand::Close { pane: left },
    ] {
        bench.send(command);
    }
    bench.quiet(|_| false).await;
}

#[tokio::test]
async fn news_of_a_message_brings_its_new_body_and_the_old_one_meanwhile() {
    let mut bench = Bench::new().await;
    bench.fake.html("m", "one");
    let id = bench.message("m", |message| message.draft = true).await;
    bench.open(id);
    assert!(bench.html(id).await.message.body().contains("one"));
    bench.fake.html("m", "two");
    bench
        .message("m", |message| {
            message.draft = true;
            message.subject = Subject::new("Another");
        })
        .await;
    bench.inputs.send(Input::Changed).unwrap();
    let shown = bench.shown().await;
    assert_eq!(shown.messages[0].message.subject.as_str(), "Another");
    assert!(bench.html(id).await.message.body().contains("one"));
    assert!(bench.html(id).await.message.body().contains("two"));
    // It was only marked: the body stays.
    let asked = bench.fake.asked("GET /messages/m");
    bench.quiet(|_| false).await;
    bench.inputs.send(Input::Changed).unwrap();
    bench.quiet(|_| false).await;
    assert_eq!(bench.fake.asked("GET /messages/m"), asked);
}

#[tokio::test]
async fn a_message_that_goes_while_it_is_open_says_so_once() {
    let mut bench = Bench::new().await;
    bench.fake.html("m", "hello");
    let id = bench.message("m", |_| {}).await;
    bench.open(id);
    bench.html(id).await;
    apply(
        &bench.store,
        bench.inbox,
        MessageChange::Remove("m".parse().unwrap()),
    )
    .await;
    bench.inputs.send(Input::Changed).unwrap();
    assert_eq!(bench.body(id).await, BodyState::Gone);
    bench.inputs.send(Input::Changed).unwrap();
    bench.quiet(|_| false).await;
    let pane = bench.open(id);
    assert_eq!(bench.event().await, ReadingEvent::Gone { pane });
}

#[tokio::test]
async fn the_next_messages_are_fetched_ahead_and_at_most_a_few() {
    let mut bench = Bench::new().await;
    let mut ids = Vec::new();
    for n in 0..8 {
        let name = format!("m{n}");
        bench.fake.html(&name, "ahead");
        ids.push(bench.message(&name, |_| {}).await);
    }
    bench.send(ReadingCommand::FetchAhead {
        messages: ids.clone(),
    });
    let store = bench.store.clone();
    let wait = async {
        while store.without_body(ids.clone()).await.unwrap() != ids[MAX_AHEAD..] {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(PATIENCE, wait).await.unwrap();
    bench.quiet(|_| false).await;
    bench.tokens().problem(Some(TokenProblem::Offline));
    bench.open(ids[0]);
    bench.html(ids[0]).await;
}

/// Going down the list: the message that is opened was on its way already, and then the ones after it are
/// asked for.
#[tokio::test]
async fn what_is_opened_while_it_is_fetched_ahead_is_fetched_once() {
    let mut bench = Bench::new().await;
    let page = ResponseTemplate::new(200).set_body_json(html_body("first"));
    let slow = page.set_delay(Duration::from_millis(400));
    bench.fake.serve("GET", "/messages/m", slow);
    bench.fake.html("n", "second");
    let id = bench.message("m", |_| {}).await;
    let next = bench.message("n", |_| {}).await;
    bench.send(ReadingCommand::FetchAhead { messages: vec![id] });
    bench.until_asked("GET /messages/m").await;
    bench.open(id);
    bench.send(ReadingCommand::FetchAhead {
        messages: vec![next],
    });
    assert!(bench.html(id).await.message.body().contains("first"));
    bench.until_asked("GET /messages/n").await;
    assert_eq!(bench.fake.asked("GET /messages/m"), 1);
}

// ----- Conversations, being seen -----

#[tokio::test]
async fn a_conversation_opens_its_newest_and_its_unread() {
    let mut bench = Bench::new().await;
    let sent = add_folder(&bench.store, bench.account(), "sent", FolderRole::SentItems).await;
    let mut ids = Vec::new();
    for (n, read) in [(0, true), (1, false), (2, true)] {
        let name = format!("m{n}");
        bench.fake.html(&name, "text");
        let change = |message: &mut RemoteMessage| {
            message.conversation = Some("talk".parse().unwrap());
            message.read = read;
        };
        ids.push(bench.message(&name, change).await);
    }
    let conversation = "talk".parse().unwrap();
    let key = ConversationKey {
        place: bench.inbox.into(),
        conversation,
    };
    let pane = bench.open_target(ReadingTarget::Conversation(key));
    let open = |shown: Shown| -> Vec<(MessageId, bool)> {
        shown
            .messages
            .iter()
            .map(|m| (m.message.id, m.open))
            .collect()
    };
    let shown = bench.shown().await;
    assert_eq!(
        open(shown),
        [(ids[2], true), (ids[1], true), (ids[0], false)]
    );
    let seen = |event| match event {
        ReadingEvent::Seen { message, .. } => Some(message),
        _ => None,
    };
    assert_eq!(bench.find(seen).await, ids[1], "the one that was not read");
    assert_eq!(bench.fake.asked("GET /messages/m0"), 0);
    bench.send(ReadingCommand::SetOpen {
        pane,
        message: ids[0],
        open: true,
    });
    bench.html(ids[0]).await;
    // The user's answer appears by itself.
    let mut answer = remote("answer", bench.clock + 5000);
    answer.conversation = Some("talk".parse().unwrap());
    let answer = put(&bench.store, sent, answer).await;
    bench.inputs.send(Input::Changed).unwrap();
    let shown = bench.shown().await;
    assert_eq!((shown.total, shown.messages[0].message.id), (4, answer));
    bench.quiet(|_| false).await;
}

/// Puts a conversation of read messages in the inbox, the oldest first.
async fn talk(bench: &mut Bench, count: usize) -> (ReadingTarget, Vec<MessageId>) {
    let mut ids = Vec::new();
    for n in 0..count {
        let name = format!("t{n}");
        bench.fake.html(&name, "text");
        let change = |message: &mut RemoteMessage| {
            message.conversation = Some("long".parse().unwrap());
            message.read = true;
        };
        ids.push(bench.message(&name, change).await);
    }
    let key = ConversationKey {
        place: bench.inbox.into(),
        conversation: "long".parse().unwrap(),
    };
    (ReadingTarget::Conversation(key), ids)
}

fn ids(shown: &Shown) -> Vec<MessageId> {
    shown.messages.iter().map(|m| m.message.id).collect()
}

#[tokio::test]
async fn a_long_conversation_folds_and_unfolds() {
    let mut bench = Bench::new().await;
    let (target, talk) = talk(&mut bench, 14).await;
    let pane = bench.open_target(target);
    let shown = bench.shown().await;
    assert_eq!(ids(&shown), [talk[13], talk[12], talk[11], talk[0]]);
    let [line] = shown.folded[..] else {
        panic!("{shown:?}");
    };
    assert_eq!((line.position, line.count, line.not_here), (3, 10, 10));
    assert_eq!((shown.total, shown.unread, shown.more_people), (14, 0, 0));
    assert_eq!(shown.people.len(), 1);
    bench.html(talk[13]).await;
    assert_eq!(
        bench.fake.asked("GET /messages/t5"),
        0,
        "folded is not read"
    );
    // What comes meanwhile is in view; the line stays.
    bench.fake.html("new", "text");
    let new = |message: &mut RemoteMessage| {
        message.conversation = Some("long".parse().unwrap());
        message.read = false;
    };
    let new = bench.message("new", new).await;
    bench.inputs.send(Input::Changed).unwrap();
    let shown = bench.shown().await;
    assert_eq!((shown.messages[0].message.id, shown.unread), (new, 1));
    assert_eq!((shown.folded[0].position, shown.folded[0].count), (4, 10));
    bench.html(new).await;
    // A row without a line changes nothing.
    bench.send(ReadingCommand::ShowMore { pane, position: 1 });
    bench.send(ReadingCommand::ShowMore { pane, position: 4 });
    let shown = bench.shown().await;
    assert_eq!((shown.messages.len(), shown.folded.len()), (15, 0));
    assert!(shown.messages[4..].iter().all(|message| !message.open));
}

#[tokio::test]
async fn a_window_stays_when_the_pane_goes_on() {
    let mut bench = Bench::new().await;
    for name in ["m", "n"] {
        bench.fake.html(name, "text");
    }
    let id = bench.message("m", |message| message.read = false).await;
    let other = bench.message("n", |_| {}).await;
    bench.open(id);
    bench.html(id).await;
    let window = PaneId(100);
    let target = ReadingTarget::Message(id);
    bench.send(ReadingCommand::OpenWindow {
        pane: window,
        target,
    });
    assert_eq!(bench.shown().await.pane, window);
    bench.html(id).await;
    assert_eq!(bench.fake.asked("GET /messages/m"), 1, "it is kept");
    let pane = bench.open(other);
    assert_eq!(bench.shown().await.pane, pane);
    bench.html(other).await;
    bench
        .quiet(|event| matches!(event, ReadingEvent::Seen { .. }))
        .await;
    // News reaches the window, and the pane's end does not end it.
    bench.send(ReadingCommand::Close { pane });
    let mut read = remote("m", bench.clock);
    read.read = true;
    put(&bench.store, bench.inbox, read).await;
    bench.inputs.send(Input::Changed).unwrap();
    let shown = bench.shown().await;
    assert_eq!((shown.pane, shown.messages[0].message.read), (window, true));
    bench.send(ReadingCommand::CloseWindow { pane: window });
    bench.send(ReadingCommand::TryAgain {
        pane: window,
        message: id,
    });
    bench.quiet(|_| false).await;
    // An account that goes closes what is open of it.
    let target = ReadingTarget::Message(id);
    bench.send(ReadingCommand::OpenWindow {
        pane: window,
        target,
    });
    bench.html(id).await;
    bench.mailboxes.send_replace(Vec::new());
    let gone = |event| match event {
        ReadingEvent::Gone { pane } => Some(pane),
        _ => None,
    };
    assert_eq!(bench.find(gone).await, window);
}

#[tokio::test]
async fn a_message_counts_as_read_when_the_user_wants_it_to() {
    let mut bench = Bench::with(|config| config.seen_after = Duration::from_millis(400)).await;
    bench.fake.html("m", "text");
    let id = bench.message("m", |message| message.read = false).await;
    let seen = |event| matches!(event, ReadingEvent::Seen { .. }).then_some(());
    let wants = |bench: &Bench, mark_read| {
        bench
            .settings
            .send_modify(|settings| settings.mark_read = mark_read);
    };
    bench.open(id);
    bench.html(id).await;
    let since = std::time::Instant::now();
    bench.find(seen).await;
    assert!(since.elapsed() < Duration::from_millis(300), "at once");
    wants(&bench, MarkRead::AfterThreeSeconds);
    bench.open(id);
    bench.html(id).await;
    let since = std::time::Instant::now();
    bench.find(seen).await;
    assert!(since.elapsed() >= Duration::from_millis(350));
    wants(&bench, MarkRead::Never);
    bench.open(id);
    bench.html(id).await;
    bench.quiet(|_| false).await;
    // The open one follows the setting.
    wants(&bench, MarkRead::OnOpen);
    bench.find(seen).await;
}

// ----- Pictures -----

const REMOTE: &str = "<p>x<img src='https://pictures.example.com/a.png' width=80 height=80></p>";

#[tokio::test]
async fn remote_pictures_wait_for_the_user() {
    let mut bench = Bench::new().await;
    for name in ["m", "n"] {
        bench.fake.html(name, REMOTE);
    }
    let id = bench.message("m", |_| {}).await;
    let other = bench.message("n", |_| {}).await;
    let pane = bench.open(id);
    assert_eq!(bench.html(id).await.pictures, RemotePictures::Blocked);
    bench.send(ReadingCommand::ShowPictures { pane, message: id });
    let html = bench.html(id).await;
    assert_eq!(
        (html.pictures, html.remote),
        (RemotePictures::Allowed, RemoteContent::Allow)
    );
    assert_eq!(bench.fake.asked("GET /messages/m"), 1);
    // Once is once.
    let pane = bench.open(id);
    assert_eq!(bench.html(id).await.pictures, RemotePictures::Blocked);
    bench.send(ReadingCommand::AlwaysShowPictures { pane, message: id });
    assert_eq!(bench.html(id).await.pictures, RemotePictures::Allowed);
    bench.restart().await;
    bench.open(other);
    assert!(bench.shown().await.messages[0].pictures_allowed);
    assert_eq!(bench.html(other).await.pictures, RemotePictures::Allowed);
    let sender = ClaimedAddress::new("PRIYA@example.com");
    bench.send(ReadingCommand::BlockPictures {
        account: bench.account(),
        sender,
    });
    assert_eq!(bench.html(other).await.pictures, RemotePictures::Blocked);
}

#[tokio::test]
async fn allowed_senders_are_listed_removed_and_brought_back() {
    let mut bench = Bench::new().await;
    bench.fake.html("m", REMOTE);
    let id = bench.message("m", |_| {}).await;
    let senders = |event| match event {
        ReadingEvent::AllowedSenders(senders) => Some(senders),
        _ => None,
    };
    let pane = bench.open(id);
    bench.html(id).await;
    bench.send(ReadingCommand::QueryAllowedSenders);
    assert_eq!(bench.find(senders).await, []);
    bench.send(ReadingCommand::AlwaysShowPictures { pane, message: id });
    let list = bench.find(senders).await;
    let [sender] = &list[..] else {
        panic!("{list:?}");
    };
    assert_eq!(sender.name.as_str(), "Priya Raman");
    let address = sender.address.clone();
    assert_eq!(address.as_str(), "priya@example.com");
    assert_eq!(bench.html(id).await.pictures, RemotePictures::Allowed);
    let other = ClaimedAddress::new("other@example.com");
    bench.send(ReadingCommand::UndoBlockSender { address: other });
    assert_eq!(bench.find(senders).await, list, "nothing to undo");
    bench.send(ReadingCommand::BlockSender {
        address: address.clone(),
    });
    assert_eq!(bench.find(senders).await, []);
    assert_eq!(bench.html(id).await.pictures, RemotePictures::Blocked);
    bench.send(ReadingCommand::UndoBlockSender { address });
    assert_eq!(bench.find(senders).await, list);
    assert_eq!(bench.html(id).await.pictures, RemotePictures::Allowed);
}

#[tokio::test]
async fn a_sender_that_may_be_another_is_not_trusted_by_address() {
    let mut bench = Bench::new().await;
    let junk = add_folder(&bench.store, bench.account(), "junk", FolderRole::JunkEmail).await;
    let account = bench.account();
    let priya = person("Priya Raman", "priya@example.com");
    bench.store.allow_pictures(account, priya).await.unwrap();
    for name in ["junk-1", "name", "for", "good"] {
        bench.fake.html(name, REMOTE);
    }
    let mut ids = vec![put(&bench.store, junk, remote("junk-1", 1)).await];
    let named = person("boss@example.org", "priya@example.com");
    ids.push(bench.message("name", |m| m.from = Some(named)).await);
    let another = person("", "another@example.org");
    ids.push(bench.message("for", |m| m.sender = Some(another)).await);
    for id in ids {
        let pane = bench.open(id);
        let shown = bench.shown().await;
        assert!(!shown.messages[0].pictures_allowed);
        assert!(!shown.messages[0].can_always_show_pictures);
        assert_eq!(bench.html(id).await.pictures, RemotePictures::Blocked);
        bench.send(ReadingCommand::AlwaysShowPictures { pane, message: id });
        assert_eq!(
            bench.html(id).await.pictures,
            RemotePictures::Allowed,
            "this once"
        );
        bench.open(id);
        assert_eq!(bench.html(id).await.pictures, RemotePictures::Blocked);
    }
    let good = bench.message("good", |_| {}).await;
    bench.open(good);
    assert_eq!(bench.html(good).await.pictures, RemotePictures::Allowed);
}

#[tokio::test]
async fn pictures_inside_are_shown_and_what_is_none_is_a_file() {
    let mut bench = Bench::new().await;
    let html = "<img src='cid:logo@x' alt=a><img src='cid:fake@x' alt=b>";
    bench.fake.html("m", html);
    let files = json!([
        inline("a1", "logo@x"),
        inline("a2", "fake@x"),
        inline("a3", "unused@x")
    ]);
    bench.fake.files("m", &files);
    bench.fake.content("m", "a1", PNG);
    bench.fake.content("m", "a2", b"<svg onload=x>");
    let id = bench.message("m", |_| {}).await;
    bench.open(id);
    let names = |attachments: &Attachments| -> Vec<String> {
        let ids = attachments.files.iter();
        ids.map(|file| file.id.attachment.to_string()).collect()
    };
    assert_eq!(names(&bench.attachments().await), ["a3"]);
    let html = bench.html(id).await;
    assert_eq!(html.parts.keys().collect::<Vec<_>>(), ["logo@x"]);
    assert_eq!(names(&bench.attachments().await), ["a2", "a3"]);
    bench.restart().await;
    bench.tokens().problem(Some(TokenProblem::Offline));
    bench.open(id);
    assert!(
        bench.html(id).await.parts.contains_key("logo@x"),
        "without a connection"
    );
    assert_eq!(bench.fake.asked("GET /messages/m/attachments/a1/$value"), 1);
}

#[tokio::test]
async fn pictures_beyond_the_messages_room_stay_files() {
    let picture = |side: u32| {
        let mut bytes = PNG[..16].to_vec();
        bytes.extend([side.to_be_bytes(), side.to_be_bytes()].concat());
        bytes.extend(&PNG[24..]);
        bytes
    };
    let mut bench = Bench::new().await;
    let ids = ["a1", "a2", "a3", "a4"];
    let html = ids.map(|id| format!("<img src='cid:{id}@x'>")).concat();
    bench.fake.html("m", &html);
    let files = ids.map(|id| inline(id, &format!("{id}@x")));
    bench.fake.files("m", &json!(files));
    for id in ids {
        bench.fake.content("m", id, &picture(8000));
    }
    let id = bench.message("m", |_| {}).await;
    bench.open(id);
    assert_eq!(bench.attachments().await.files.len(), 0);
    let shown = bench.html(id).await;
    assert!(shown.parts_left_out);
    assert_eq!(
        (shown.parts.len(), bench.attachments().await.files.len()),
        (2, 2)
    );
    // The same when they are kept, and for whoever asks which files the message has.
    bench.restart().await;
    bench.open(id);
    let shown = bench.html(id).await;
    assert_eq!((shown.parts.len(), shown.parts_left_out), (2, true));
}

#[tokio::test]
async fn what_is_opened_while_it_is_kept_is_fetched_once() {
    let mut bench = Bench::new().await;
    let slow = |answer: ResponseTemplate| answer.set_delay(Duration::from_millis(300));
    let page = html_body("text<img src='cid:logo@x'>");
    let page = ResponseTemplate::new(200).set_body_json(page);
    bench.fake.serve("GET", "/messages/m", slow(page));
    bench.fake.files("m", &json!([inline("a1", "logo@x")]));
    let picture = "/messages/m/attachments/a1/$value";
    bench.fake.serve("GET", picture, slow(bytes_answer(PNG)));
    let id = bench.message("m", |_| {}).await;
    let (store, clients, locks) = (
        bench.store.clone(),
        bench.clients.clone(),
        bench.locks.clone(),
    );
    let (account, tokens) = (bench.account(), bench.tokens());
    let keeping = tokio::spawn(async move {
        let client = clients.mailbox(account, &tokens).unwrap();
        let what = my_mail_store::ToFetch::Body(id);
        Box::pin(ahead::fetch(
            &store,
            &client,
            &tokens,
            account,
            (&locks, None),
            &what,
        ))
        .await
    });
    // Its picture is on the way when the user opens the message.
    bench.until_asked(&format!("GET {picture}")).await;
    bench.open(id);
    assert!(bench.html(id).await.parts.contains_key("logo@x"));
    assert_eq!(keeping.await.unwrap(), ahead::Ahead::Done);
    assert_eq!(bench.fake.asked("GET /messages/m"), 1);
    assert_eq!(bench.fake.asked(&format!("GET {picture}")), 1);
}

/// Down the list, the next message is wanted before and after: its picture, on the way when the one before it is
/// opened, is not given up.
#[tokio::test]
async fn what_is_still_wanted_ahead_is_not_asked_for_again() {
    let mut bench = Bench::new().await;
    bench.fake.html("next", "text<img src='cid:logo@x'>");
    bench.fake.html("first", "first");
    bench.fake.files("next", &json!([inline("a1", "logo@x")]));
    let picture = "/messages/next/attachments/a1/$value";
    let slow = bytes_answer(PNG).set_delay(Duration::from_millis(400));
    bench.fake.serve("GET", picture, slow);
    let next = bench.message("next", |_| {}).await;
    let first = bench.message("first", |_| {}).await;
    let ahead = |messages| ReadingCommand::FetchAhead { messages };
    bench.send(ahead(vec![first, next]));
    bench.until_asked(&format!("GET {picture}")).await;
    // As the list says it: what is opened, then what comes after it.
    bench.open(first);
    bench.send(ahead(vec![next]));
    bench.body(first).await;
    bench.open(next);
    bench.send(ahead(vec![first]));
    assert!(bench.html(next).await.parts.contains_key("logo@x"));
    assert_eq!(bench.fake.asked("GET /messages/next"), 1);
    assert_eq!(bench.fake.asked(&format!("GET {picture}")), 1);
}

/// Somewhere else in the list it makes way.
#[tokio::test]
async fn what_is_not_wanted_ahead_any_more_is_given_up() {
    let mut bench = Bench::new().await;
    let endless = ResponseTemplate::new(200).set_delay(PATIENCE * 10);
    bench.fake.serve("GET", "/messages/left", endless);
    bench.fake.html("opened", "opened");
    bench.fake.html("after", "after");
    let left = bench.message("left", |_| {}).await;
    let opened = bench.message("opened", |_| {}).await;
    let after = bench.message("after", |_| {}).await;
    let ahead = |messages| ReadingCommand::FetchAhead { messages };
    bench.send(ahead(vec![left]));
    bench.until_asked("GET /messages/left").await;
    bench.open(opened);
    bench.send(ahead(vec![after]));
    bench.body(opened).await;
    bench.until_asked("GET /messages/after").await;
}

/// The pictures of a message that nobody looks at yet leave the connections to the one that is opened.
#[tokio::test]
async fn pictures_are_fetched_ahead_one_at_a_time() {
    let mut bench = Bench::new().await;
    bench
        .fake
        .html("m", "<img src='cid:a@x'><img src='cid:b@x'>");
    let files = json!([inline("a1", "a@x"), inline("a2", "b@x")]);
    bench.fake.files("m", &files);
    let pictures = ["a1", "a2"].map(|id| format!("/messages/m/attachments/{id}/$value"));
    let endless = || bytes_answer(PNG).set_delay(PATIENCE * 10);
    for picture in &pictures {
        bench.fake.serve("GET", picture, endless());
    }
    let id = bench.message("m", |_| {}).await;
    let asked = |bench: &Bench| {
        let asked = pictures
            .iter()
            .map(|one| bench.fake.asked(&format!("GET {one}")));
        asked.sum::<usize>()
    };
    bench.send(ReadingCommand::FetchAhead { messages: vec![id] });
    bench.until_asked(&format!("GET {}", pictures[0])).await;
    bench.quiet(|_| false).await;
    assert_eq!(asked(&bench), 1);
}

#[tokio::test]
async fn a_picture_the_reader_waits_for_is_not_fetched_with_the_files() {
    let mut bench = Bench::new().await;
    bench.fake.html("m", "text<img src='cid:logo@x'>");
    bench.fake.files("m", &json!([inline("a1", "logo@x")]));
    let picture = "/messages/m/attachments/a1/$value";
    let slow = bytes_answer(PNG).set_delay(Duration::from_millis(300));
    bench.fake.serve("GET", picture, slow);
    let id = bench.message("m", |_| {}).await;
    bench.open(id);
    // The text is kept already: what is left to keep are its files.
    bench.until_asked(&format!("GET {picture}")).await;
    let (account, tokens) = (bench.account(), bench.tokens());
    let client = bench.clients.mailbox(account, &tokens).unwrap();
    let what = my_mail_store::ToFetch::Files(id, vec!["a1".parse().unwrap()]);
    let (store, locks) = (&bench.store, &bench.locks);
    let kept = Box::pin(ahead::fetch(
        store,
        &client,
        &tokens,
        account,
        (locks, None),
        &what,
    ));
    let kept = kept.await;
    assert_eq!(kept, ahead::Ahead::Done);
    assert!(bench.html(id).await.parts.contains_key("logo@x"));
    assert_eq!(bench.fake.asked(&format!("GET {picture}")), 1);
}

#[tokio::test]
async fn a_large_file_on_its_way_does_not_hold_the_pictures() {
    let mut bench = Bench::new().await;
    bench.fake.html("m", "text<img src='cid:logo@x'>");
    // Senders give files a Content-ID too, though the text shows them nowhere.
    let files = json!([inline("a1", "logo@x"), inline("a2", "film@x")]);
    bench.fake.files("m", &files);
    let (picture, film) = (
        "/messages/m/attachments/a1/$value",
        "/messages/m/attachments/a2/$value",
    );
    bench.fake.serve("GET", picture, ResponseTemplate::new(500));
    // Longer than this test waits for anything.
    let endless = bytes_answer(b"film").set_delay(PATIENCE * 10);
    bench.fake.serve("GET", film, endless);
    let id = bench.message("m", |_| {}).await;
    bench.open(id);
    assert!(bench.html(id).await.parts.is_empty());
    let (account, tokens) = (bench.account(), bench.tokens());
    let client = bench.clients.mailbox(account, &tokens).unwrap();
    let (store, locks) = (bench.store.clone(), bench.locks.clone());
    let keeping = tokio::spawn(async move {
        let what = my_mail_store::ToFetch::Files(id, vec!["a2".parse().unwrap()]);
        Box::pin(ahead::fetch(
            &store,
            &client,
            &tokens,
            account,
            (&locks, None),
            &what,
        ))
        .await
    });
    bench.until_asked(&format!("GET {film}")).await;
    // The picture can be had now.
    bench.fake.serve("GET", picture, bytes_answer(PNG));
    bench.restart().await;
    bench.open(id);
    assert!(bench.html(id).await.parts.contains_key("logo@x"));
    assert!(!keeping.is_finished());
    keeping.abort();
}

#[tokio::test]
async fn a_slow_picture_does_not_hold_the_message() {
    let short = |config: &mut ReadingConfig| config.pictures_patience = Duration::from_millis(50);
    let mut bench = Bench::with(short).await;
    bench.fake.html("m", "text<img src='cid:logo@x'>");
    bench.fake.files("m", &json!([inline("a1", "logo@x")]));
    let slow = bytes_answer(PNG).set_delay(Duration::from_millis(1200));
    bench
        .fake
        .serve("GET", "/messages/m/attachments/a1/$value", slow);
    let id = bench.message("m", |_| {}).await;
    bench.open(id);
    assert!(bench.html(id).await.parts.is_empty());
    let shown = bench.html(id).await;
    assert_eq!((shown.parts.len(), shown.parts_left_out), (1, false));
}

// ----- Links -----

#[tokio::test]
async fn links_open_unless_they_mislead() {
    let mut bench = Bench::new().await;
    let html = "<a href='https://example.com/a'>here</a>\
                <a href='https://evil.example.net/'>www.example.com</a>";
    bench.fake.html("m", html);
    let id = bench.message("m", |_| {}).await;
    let pane = bench.open(id);
    bench.html(id).await;
    let open = |url: &str, confirmed| ReadingCommand::OpenLink {
        pane,
        message: id,
        url: url.into(),
        confirmed,
        window: ParentWindow::none(),
    };
    let question = |event| match event {
        ReadingEvent::LinkQuestion { url, claims, .. } => Some((url, claims)),
        _ => None,
    };
    for refused in [
        "file:///etc/passwd",
        "javascript:x()",
        "https://a.example/\n",
        "",
    ] {
        bench.send(open(refused, true));
    }
    bench.send(open("https://example.com/a", false));
    bench.send(open("https://evil.example.net/", false));
    let (url, claims) = bench.find(question).await;
    assert_eq!(url, "https://evil.example.net/");
    assert_eq!(claims.as_deref(), Some("www.example.com"));
    bench.send(open("https://unknown.example/", false));
    assert_eq!(bench.find(question).await.1, None);
    *bench.desk.refuses.lock().unwrap() = Some(2);
    bench.send(open("https://evil.example.net/", true));
    let failed = |event| matches!(event, ReadingEvent::LinkFailed { .. }).then_some(());
    bench.find(failed).await;
    let mut links = bench.desk.links.lock().unwrap().clone();
    links.sort();
    assert_eq!(
        links,
        ["https://evil.example.net/", "https://example.com/a"]
    );
}

#[tokio::test]
async fn a_misleading_link_is_asked_about_however_the_view_spells_it() {
    let mut bench = Bench::new().await;
    let html = "<a href='https://xn--80ak6aa92e.com/login'>https://apple.com/login</a>\
                <a href='https://example.com/a%20b/caf%C3%A9'>honest</a>";
    bench.fake.html("m", html);
    let id = bench.message("m", |_| {}).await;
    let pane = bench.open(id);
    bench.html(id).await;
    let open = |url: &str| ReadingCommand::OpenLink {
        pane,
        message: id,
        url: url.into(),
        confirmed: false,
        window: ParentWindow::none(),
    };
    let question = |event| match event {
        ReadingEvent::LinkQuestion { url, claims, .. } => Some((url, claims)),
        _ => None,
    };
    bench.send(open("https://example.com/a b/caf\u{e9}"));
    for spelled in [
        "https://\u{430}\u{440}\u{440}\u{4cf}\u{435}.com/login",
        "https://xn--80ak6aa92e.com/login",
        "https://\u{430}\u{440}\u{440}\u{4cf}\u{435}.com/elsewhere",
    ] {
        bench.send(open(spelled));
        let (url, claims) = bench.find(question).await;
        assert!(url.starts_with("https://xn--80ak6aa92e.com/"), "{url}");
        assert_eq!(claims.as_deref(), Some("apple.com"), "{spelled}");
    }
    let opened = bench.desk.links.lock().unwrap().clone();
    assert_eq!(opened, ["https://example.com/a%20b/caf%C3%A9"]);
}

#[tokio::test]
async fn a_link_to_an_address_is_written_here() {
    let mut bench = Bench::new().await;
    let html = "<a href='mailto:team@example.com?subject=Hi&amp;attach=/etc/passwd'>write</a>";
    bench.fake.html("m", html);
    let id = bench.message("m", |_| {}).await;
    let pane = bench.open(id);
    let shown = bench.html(id).await;
    let url = shown.message.report().links[0].target.clone();
    let open = |url: &str| ReadingCommand::OpenLink {
        pane,
        message: id,
        url: url.into(),
        confirmed: true,
        window: ParentWindow::none(),
    };
    bench.send(open(&url));
    let link = loop {
        let event = tokio::time::timeout(PATIENCE, bench.events.recv());
        match event.await.expect("an event in time").unwrap() {
            Event::App(crate::AppEvent::Write { link, activation }) => {
                assert_eq!(activation, None);
                break link;
            }
            Event::Reading(_) => {}
            other => panic!("{other:?}"),
        }
    };
    assert_eq!((link.to.len(), &*link.subject), (1, "Hi"));
    bench.send(open("mailto:nobody"));
    let failed = |event| matches!(event, ReadingEvent::LinkFailed { .. }).then_some(());
    bench.find(failed).await;
    assert_eq!(*bench.desk.links.lock().unwrap(), Vec::<String>::new());
}

// ----- Attachments -----

/// A message with these files, open.
async fn with_files(bench: &mut Bench, files: &Value) -> MessageId {
    bench.fake.html("m", "text");
    bench.fake.files("m", files);
    let id = bench
        .message("m", |message| message.has_attachments = true)
        .await;
    bench.open(id);
    bench.attachments().await;
    id
}

fn file_id(message: MessageId, id: &str) -> FileId {
    FileId {
        message,
        attachment: id.parse().unwrap(),
    }
}

fn open_file(message: MessageId, id: &str) -> ReadingCommand {
    let window = ParentWindow::none();
    ReadingCommand::OpenAttachment {
        file: file_id(message, id),
        window,
    }
}

fn names_in(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).unwrap();
    let mut names: Vec<_> = entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// The copies of opened attachments.
fn copies(bench: &Bench) -> usize {
    std::fs::read_dir(bench.dir.path().join("cache/opened")).map_or(0, Iterator::count)
}

#[tokio::test]
async fn an_attachment_opens_from_a_private_copy() {
    let mut bench = Bench::new().await;
    let id = with_files(&mut bench, &json!([file("a", "../plan.pdf", 4)])).await;
    bench.fake.content("m", "a", b"%PDF");
    for _ in 0..2 {
        bench.send(open_file(id, "a"));
        assert_eq!(bench.file().await, FileState::Opened);
    }
    assert_eq!(bench.fake.asked("GET /messages/m/attachments/a/$value"), 1);
    let opened = bench.desk.files.lock().unwrap().clone();
    assert_eq!(opened.len(), 2);
    let (name, bytes, read_only) = &opened[0];
    assert!(!name.contains('/') && name.ends_with("plan.pdf"), "{name}");
    assert_eq!((bytes.as_slice(), *read_only), (&b"%PDF"[..], true));
    for (code, state) in [
        (1, FileState::Cancelled),
        (2, FileState::Failed(FileProblem::NoApplication)),
    ] {
        *bench.desk.refuses.lock().unwrap() = Some(code);
        bench.send(open_file(id, "a"));
        assert_eq!(bench.file().await, state);
    }
    assert_eq!(copies(&bench), 1);
    bench.restart().await;
    bench.send(ReadingCommand::Close { pane: PaneId(0) });
    bench.quiet(|_| false).await;
    assert_eq!(copies(&bench), 0, "the next start cleans up");
}

#[tokio::test]
async fn programs_are_saved_and_never_opened() {
    let mut bench = Bench::new().await;
    let files = json!([file("a", "setup.sh", 9), file("b", "notes.txt", 9)]);
    let id = with_files(&mut bench, &files).await;
    bench.fake.content("m", "a", b"#!/bin/sh");
    bench.fake.content("m", "b", b"#!/bin/sh");
    let program = FileState::Failed(FileProblem::Program);
    bench.send(open_file(id, "a"));
    assert_eq!(bench.file().await, program);
    assert_eq!(bench.fake.asked("GET /messages/m/attachments/a/$value"), 0);
    bench.send(open_file(id, "b"));
    assert_eq!(bench.file().await, program, "whatever its name says");
    assert!(bench.desk.files.lock().unwrap().is_empty());
    assert_eq!(copies(&bench), 0);
    let to = bench.dir.path().join("setup.sh");
    bench.send(ReadingCommand::SaveAttachment {
        file: file_id(id, "a"),
        to: to.clone(),
    });
    assert_eq!(bench.file().await, FileState::Saved(to.clone()));
    assert_no_program(&to);
}

#[tokio::test]
async fn a_file_is_saved_whole_or_not_at_all() {
    let mut bench = Bench::new().await;
    let id = with_files(&mut bench, &json!([file("a", "plan.pdf", 3)])).await;
    let folder = bench.dir.path().join("saved");
    std::fs::create_dir(&folder).unwrap();
    let to = folder.join("plan.pdf");
    std::fs::write(&to, "old").unwrap();
    let save = |to: &Path| ReadingCommand::SaveAttachment {
        file: file_id(id, "a"),
        to: to.to_path_buf(),
    };
    for (answer, reason) in [
        (error(404, "ErrorItemNotFound"), ProblemReason::NotFound),
        (error(503, "ServiceUnavailable"), ProblemReason::NoAnswer),
    ] {
        bench
            .fake
            .serve("GET", "/messages/m/attachments/a/$value", answer);
        bench.send(save(&to));
        match bench.file().await {
            FileState::Failed(FileProblem::Fetch(problem)) => assert_eq!(problem.reason, reason),
            other => panic!("{other:?}"),
        }
        assert_eq!(std::fs::read(&to).unwrap(), b"old");
        assert_eq!(names_in(&folder), ["plan.pdf"]);
    }
    bench.fake.content("m", "a", &vec![0; 17 * 1024 * 1024]);
    bench.send(save(&to));
    assert_eq!(bench.file().await, FileState::Failed(FileProblem::TooLarge));
    bench.fake.content("m", "a", b"new");
    bench.send(save(&to));
    assert_eq!(bench.file().await, FileState::Saved(to.clone()));
    assert_eq!(std::fs::read(&to).unwrap(), b"new");
    assert_eq!(names_in(&folder), ["plan.pdf"]);
    bench.send(save(&folder.join("none/plan.pdf")));
    assert_eq!(bench.file().await, FileState::Failed(FileProblem::NoFolder));
    // A place no file can be made in; a full disk is checked with the errors (`files.rs`).
    bench.send(save(Path::new("/proc/plan.pdf")));
    assert!(matches!(bench.file().await, FileState::Failed(_)));
}

#[tokio::test]
async fn a_message_is_saved_as_it_is_on_the_wire() {
    let mut bench = Bench::new().await;
    let id = bench.message("m", |_| {}).await;
    let folder = bench.dir.path().join("saved");
    std::fs::create_dir(&folder).unwrap();
    let to = folder.join("Plans.eml");
    std::fs::write(&to, "old").unwrap();
    let save = |to: &Path| ReadingCommand::SaveMessage {
        message: id,
        to: to.to_path_buf(),
    };
    bench
        .fake
        .serve("GET", "/messages/m/$value", error(404, "ErrorItemNotFound"));
    bench.send(save(&to));
    match bench.saved().await {
        Err(FileProblem::Fetch(problem)) => assert_eq!(problem.reason, ProblemReason::NotFound),
        other => panic!("{other:?}"),
    }
    assert_eq!(std::fs::read(&to).unwrap(), b"old");
    let mail = b"Subject: Plans\r\n\r\nHello\r\n";
    bench
        .fake
        .serve("GET", "/messages/m/$value", bytes_answer(mail));
    bench.send(save(&to));
    assert_eq!(bench.saved().await, Ok(to.clone()));
    assert_eq!(std::fs::read(&to).unwrap(), mail);
    assert_eq!(names_in(&folder), ["Plans.eml"]);
    bench.send(save(&folder.join("none/Plans.eml")));
    assert_eq!(bench.saved().await, Err(FileProblem::NoFolder));
    let gone = MessageId::from_raw(9_999).unwrap();
    bench.send(ReadingCommand::SaveMessage { message: gone, to });
    assert!(matches!(bench.saved().await, Err(FileProblem::Fetch(_))));
}

#[tokio::test]
async fn a_source_is_text_and_only_its_start() {
    let mut bench = Bench::new().await;
    let id = bench.message("m", |_| {}).await;
    let ask = |request| ReadingCommand::QuerySource {
        request,
        message: id,
    };
    let serve = |bench: &Bench, answer| bench.fake.serve("GET", "/messages/m/$value", answer);
    serve(&bench, bytes_answer(b"Subject: Plans\r\n\r\n<b>Hello</b>"));
    bench.send(ask(1));
    let (request, source) = bench.source().await;
    let source = source.unwrap();
    assert_eq!(request, 1);
    assert_eq!(source.text, "Subject: Plans\n\n<b>Hello</b>");
    assert!(source.whole);
    assert!(!format!("{source:?}").contains("Hello"));
    serve(&bench, bytes_answer(&vec![b'a'; 3 * MAX_SOURCE_BYTES]));
    bench.send(ask(2));
    let source = bench.source().await.1.unwrap();
    assert_eq!((source.text.len(), source.whole), (MAX_SOURCE_BYTES, false));
    serve(&bench, error(503, "ServiceUnavailable"));
    bench.send(ask(3));
    let problem = bench.source().await.1.unwrap_err();
    assert_eq!(problem.reason, ProblemReason::NoAnswer);
    let gone = MessageId::from_raw(9_999).unwrap();
    bench.send(ReadingCommand::QuerySource {
        request: 4,
        message: gone,
    });
    let problem = bench.source().await.1.unwrap_err();
    assert_eq!(problem.reason, ProblemReason::NotFound);
}

#[tokio::test]
async fn a_source_nobody_waits_for_is_not_told() {
    let mut bench = Bench::new().await;
    let id = bench.message("m", |_| {}).await;
    let slow = || bytes_answer(b"slow").set_delay(Duration::from_millis(200));
    bench.fake.serve("GET", "/messages/m/$value", slow());
    let ask = |request| ReadingCommand::QuerySource {
        request,
        message: id,
    };
    bench.send(ask(1));
    bench.send(ask(2));
    assert_eq!(bench.source().await.0, 2);
    bench.send(ask(3));
    bench.send(ReadingCommand::CloseSource);
    bench.quiet(|_| false).await;
}

#[tokio::test]
async fn a_download_can_be_stopped_and_goes_on_without_its_message() {
    let mut bench = Bench::new().await;
    let files = json!([file("a", "a.bin", 3), file("b", "b.bin", 3)]);
    let id = with_files(&mut bench, &files).await;
    let slow = bytes_answer(b"abc").set_delay(Duration::from_millis(300));
    for name in ["a", "b"] {
        let path = format!("/messages/m/attachments/{name}/$value");
        bench.fake.serve("GET", &path, slow.clone());
    }
    let folder = bench.dir.path().join("saved");
    std::fs::create_dir(&folder).unwrap();
    let all = ReadingCommand::SaveAllAttachments {
        message: id,
        folder: folder.clone(),
    };
    bench.send(all.clone());
    let begun = |event| match event {
        ReadingEvent::File {
            state: FileState::Downloading { total, .. },
            ..
        } => Some(total),
        _ => None,
    };
    assert_eq!(bench.find(begun).await, 3);
    bench.send(ReadingCommand::Close {
        pane: PaneId(bench.panes),
    });
    bench.send(ReadingCommand::CancelAttachment {
        file: file_id(id, "a"),
    });
    assert_eq!(bench.file().await, FileState::Cancelled);
    assert_eq!(bench.file().await, FileState::Saved(folder.join("b.bin")));
    bench.quiet(|_| false).await;
    assert_eq!(names_in(&folder), ["b.bin"], "nothing is left of the other");
    bench.send(all);
    let mut saved = Vec::new();
    for _ in 0..2 {
        match bench.file().await {
            FileState::Saved(path) => saved.push(path),
            other => panic!("{other:?}"),
        }
    }
    saved.sort();
    assert_eq!(saved, [folder.join("a.bin"), folder.join("b (2).bin")]);
}

#[tokio::test]
async fn links_to_the_cloud_open_the_message_on_the_web() {
    let mut bench = Bench::new().await;
    let link = json!({
        "@odata.type": "#microsoft.graph.referenceAttachment", "id": "a", "name": "budget.xlsx",
        "contentType": null, "size": 100, "isInline": false,
    });
    let id = with_files(&mut bench, &json!([link])).await;
    // The name is the sender's. Where it leads is said beside it.
    let (body, _) = bench.store.body(id).await.unwrap().unwrap();
    let files = load::files_of(id, &body, &std::collections::HashSet::new(), false);
    let hosts: Vec<_> = files.iter().map(|file| file.link_host.as_deref()).collect();
    assert_eq!(hosts, [Some("outlook.example.com")]);
    bench.send(open_file(id, "a"));
    assert_eq!(bench.file().await, FileState::Opened);
    let links = bench.desk.links.lock().unwrap().clone();
    assert_eq!(links, ["https://outlook.example.com/x"]);
    let to = bench.dir.path().join("x");
    bench.send(ReadingCommand::SaveAttachment {
        file: file_id(id, "a"),
        to,
    });
    let nothing = FileState::Failed(FileProblem::NothingToSave);
    assert_eq!(bench.file().await, nothing);
    bench.send(open_file(id, "missing"));
    assert!(matches!(
        bench.file().await,
        FileState::Failed(FileProblem::Fetch(_))
    ));
}

/// Microsoft counts no inline file, and the text does not show this one: only the list tells.
#[tokio::test]
async fn an_inline_file_that_the_text_does_not_show_is_listed() {
    let mut bench = Bench::new().await;
    bench.fake.html("m", "See the contract");
    bench
        .fake
        .files("m", &json!([inline("a", "not-in-the-text@x")]));
    let id = bench.message("m", |_| {}).await;
    bench.open(id);
    assert_eq!(bench.attachments().await.files.len(), 1);
    let (body, _) = bench.store.body(id).await.unwrap().unwrap();
    assert_eq!(body.attachments.len(), 1);
}

#[tokio::test]
async fn a_message_shows_when_its_attachments_cannot_be_listed() {
    let mut bench = Bench::new().await;
    bench.fake.html("m", "text");
    bench.fake.serve(
        "GET",
        "/messages/m/attachments",
        error(503, "ServiceUnavailable"),
    );
    let id = bench
        .message("m", |message| message.has_attachments = true)
        .await;
    bench.open(id);
    let attachments = bench.attachments().await;
    assert_eq!(attachments.problem.unwrap().reason, ProblemReason::NoAnswer);
    bench.html(id).await;
    // It is not taken for a message without attachments next time.
    bench.fake.files("m", &json!([file("a", "a.txt", 1)]));
    bench.open(id);
    assert_eq!(bench.attachments().await.files.len(), 1);
}

// ----- Invitations -----

const EVENT: &str = "/events/e";

fn event(response: &str) -> Value {
    json!({
        "id": "e", "subject": "Q1 planning", "isAllDay": false, "isCancelled": false,
        "isOrganizer": false, "responseRequested": true, "allowNewTimeProposals": true,
        "seriesMasterId": null, "showAs": "tentative", "type": "singleInstance",
        "responseStatus": {"response": response, "time": "0001-01-01T00:00:00Z"},
        "start": {"dateTime": "2099-12-17T13:00:00.0000000", "timeZone": "UTC"},
        "end": {"dateTime": "2099-12-17T14:00:00.0000000", "timeZone": "UTC"},
        "location": {"displayName": "Room 4"},
        "organizer": {"emailAddress": {"name": "Priya", "address": "priya@example.com"}},
    })
}

/// Serves the invitation `m` with its event as it is.
fn invite(fake: &Fake, event: &Value) {
    let mut message = html_body("Let's plan");
    message["@odata.type"] = json!("#microsoft.graph.eventMessageRequest");
    message["meetingMessageType"] = json!("meetingRequest");
    message["subject"] = json!("Invitation: Q1 planning");
    message["event"] = event.clone();
    fake.json("/messages/m", &message);
    fake.json(EVENT, event);
}

async fn invited(bench: &mut Bench) -> MessageId {
    invite(&bench.fake, &event("notResponded"));
    let mut busy = event("accepted");
    busy["id"] = json!("other");
    busy["subject"] = json!("Stand-up");
    busy["showAs"] = json!("busy");
    let own = event("notResponded");
    bench
        .fake
        .json("/calendarView", &json!({"value": [own, busy]}));
    let id = bench
        .message("m", |message| {
            message.meeting = Some(MeetingMessage::Request);
        })
        .await;
    bench.open(id);
    let known = |card: &Invitation| card.availability != Availability::Unknown;
    let card = bench.card(known).await;
    assert!(card.can_answer && card.can_propose);
    assert_eq!(
        (card.title.as_str(), card.location.as_str()),
        ("Q1 planning", "Room 4")
    );
    match &card.availability {
        Availability::Conflicts(with) => {
            assert_eq!(with.len(), 1, "never with itself");
            assert_eq!(with[0].title, "Stand-up");
        }
        other => panic!("{other:?}"),
    }
    id
}

fn answer(message: MessageId, answer: InvitationAnswer) -> ReadingCommand {
    ReadingCommand::AnswerInvitation {
        message,
        answer,
        propose: None,
        comment: String::new(),
    }
}

const ACCEPT: &str = "POST /events/e/accept";

fn accepts(bench: &Bench, answer: ResponseTemplate) {
    bench.fake.serve("POST", "/events/e/accept", answer);
}

#[allow(clippy::needless_pass_by_value)] // As `Bench::find` hands events over.
fn is_sent(event: ReadingEvent) -> Option<InvitationAnswer> {
    match event {
        ReadingEvent::AnswerSent { answer, .. } => Some(answer),
        _ => None,
    }
}

fn over(card: &Invitation) -> bool {
    !matches!(
        card.progress,
        AnswerProgress::Waiting { .. } | AnswerProgress::Sending
    )
}

#[tokio::test]
async fn an_answer_waits_for_undo_and_is_sent() {
    let mut bench = Bench::new().await;
    let id = invited(&mut bench).await;
    accepts(&bench, ResponseTemplate::new(202));
    bench.send(answer(id, InvitationAnswer::Accepted));
    let card = bench.card(|_| true).await;
    assert!(matches!(
        card.progress,
        AnswerProgress::Waiting { delayed: false, .. }
    ));
    assert_eq!(card.answer, Some(InvitationAnswer::Accepted));
    bench.send(ReadingCommand::UndoAnswer { message: id });
    let card = bench.card(|_| true).await;
    assert_eq!((card.progress, card.answer), (AnswerProgress::None, None));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(bench.fake.asked(ACCEPT), 0);
    bench.send(answer(id, InvitationAnswer::Accepted));
    assert_eq!(bench.find(is_sent).await, InvitationAnswer::Accepted);
    let card = bench.card(over).await;
    assert_eq!(card.answer, Some(InvitationAnswer::Accepted));
    assert_eq!(bench.fake.sent(ACCEPT), [json!({"sendResponse": true})]);
    assert_eq!(bench.store.pending_answers().await.unwrap(), Vec::new());
    // The card is kept: it shows at once without a connection.
    bench.restart().await;
    bench.tokens().problem(Some(TokenProblem::Offline));
    bench.open(id);
    let card = bench.card(|_| true).await;
    assert_eq!(card.answer, Some(InvitationAnswer::Accepted));
    assert_eq!(card.availability, Availability::Unknown);
}

/// From and to: an hour, a day after the meeting of [`event`].
fn another_time() -> (Timestamp, Timestamp) {
    let at = Timestamp::from_unix_millis;
    let start = 4_101_195_600_000 + 86_400_000; // 2099-12-18 13:00 UTC
    (at(start), at(start + 3_600_000))
}

fn propose(message: MessageId, answer: InvitationAnswer) -> ReadingCommand {
    ReadingCommand::AnswerInvitation {
        message,
        answer,
        propose: Some(another_time()),
        comment: "Later?".into(),
    }
}

const MAYBE: &str = "POST /events/e/tentativelyAccept";

fn takes_maybe(bench: &Bench) {
    let path = "/events/e/tentativelyAccept";
    bench.fake.serve("POST", path, ResponseTemplate::new(202));
}

#[tokio::test]
async fn another_time_is_proposed_with_a_maybe_that_can_be_taken_back() {
    let mut bench = Bench::new().await;
    let id = invited(&mut bench).await;
    takes_maybe(&bench);
    bench.send(propose(id, InvitationAnswer::Tentative));
    let card = bench.card(|_| true).await;
    assert!(matches!(card.progress, AnswerProgress::Waiting { .. }));
    assert_eq!(card.answer, Some(InvitationAnswer::Tentative));
    assert_eq!(card.proposed, Some(another_time()));
    bench.send(ReadingCommand::UndoAnswer { message: id });
    let card = bench.card(|_| true).await;
    assert_eq!((card.answer, card.proposed), (None, None));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(bench.fake.asked(MAYBE), 0);

    bench.send(propose(id, InvitationAnswer::Tentative));
    assert_eq!(bench.find(is_sent).await, InvitationAnswer::Tentative);
    let sent = json!({
        "comment": "Later?",
        "sendResponse": true,
        "proposedNewTime": {
            "start": {"dateTime": "2099-12-18T13:00:00", "timeZone": "UTC"},
            "end": {"dateTime": "2099-12-18T14:00:00", "timeZone": "UTC"},
        },
    });
    assert_eq!(bench.fake.sent(MAYBE), [sent]);
    let card = bench.card(over).await;
    assert_eq!(card.proposed, Some(another_time()));
    assert!(card.can_propose, "it can be changed");
    // The server has the answer and says nothing of the time: the card still does, and at the next
    // start too.
    invite(&bench.fake, &event("tentativelyAccepted"));
    bench.restart().await;
    bench.open(id);
    let known = |card: &Invitation| card.availability != Availability::Unknown;
    assert_eq!(bench.card(known).await.proposed, Some(another_time()));
    // Another answer proposes nothing any more.
    accepts(&bench, ResponseTemplate::new(202));
    bench.send(answer(id, InvitationAnswer::Accepted));
    assert_eq!(bench.card(|_| true).await.proposed, None);
}

#[tokio::test]
async fn another_time_is_proposed_with_a_no() {
    let mut bench = Bench::new().await;
    let id = invited(&mut bench).await;
    let decline = "/events/e/decline";
    bench
        .fake
        .serve("POST", decline, ResponseTemplate::new(202));
    bench.send(propose(id, InvitationAnswer::Declined));
    bench.find(is_sent).await;
    let sent = bench.fake.sent("POST /events/e/decline");
    assert_eq!(sent[0]["comment"], "Later?");
    assert!(sent[0]["proposedNewTime"].is_object(), "{sent:?}");
    let card = bench.card(over).await;
    assert_eq!(card.state, InvitationState::NotInCalendar);
    assert_eq!(card.proposed, Some(another_time()));
    assert!(!card.can_answer && !card.can_propose);
}

#[tokio::test]
async fn a_proposal_waits_for_the_connection_and_is_checked_again_when_it_goes() {
    let change = |config: &mut ReadingConfig| config.retry_after = Duration::from_hours(1);
    let delayed =
        |card: &Invitation| matches!(card.progress, AnswerProgress::Waiting { delayed: true, .. });
    let reason = |card: Invitation| match card.progress {
        AnswerProgress::Failed(problem) => problem.reason,
        other => panic!("{other:?}"),
    };

    let mut bench = Bench::with(change).await;
    let id = invited(&mut bench).await;
    takes_maybe(&bench);
    bench.tokens().problem(Some(TokenProblem::Offline));
    bench.send(propose(id, InvitationAnswer::Tentative));
    let card = bench.card(delayed).await;
    assert_eq!(card.proposed, Some(another_time()));
    bench.restart().await;
    bench.tokens().problem(None);
    bench.find(is_sent).await;
    assert!(bench.fake.sent(MAYBE)[0]["proposedNewTime"].is_object());

    // Meanwhile the organiser takes no other time any more: the answer alone is not sent instead.
    let mut bench = Bench::with(change).await;
    let id = invited(&mut bench).await;
    let mut closed = event("notResponded");
    closed["allowNewTimeProposals"] = json!(false);
    bench.fake.json(EVENT, &closed);
    bench.send(propose(id, InvitationAnswer::Tentative));
    let card = bench.card(over).await;
    assert_eq!((card.answer, card.proposed), (None, None));
    assert_eq!(reason(card), ProblemReason::NoProposals);

    // The time came while it waited.
    let pending = PendingAnswer {
        account: bench.account(),
        event: "e".parse().unwrap(),
        message: id,
        answer: InvitationAnswer::Tentative,
        before: None,
        propose: Some((
            Timestamp::from_unix_millis(1),
            Timestamp::from_unix_millis(2),
        )),
        comment: String::new(),
        due_at: Timestamp::from_unix_millis(1),
        asked_at: None,
    };
    bench.stop().await;
    bench.store.put_answer(pending).await.unwrap();
    bench.fake.json(EVENT, &event("notResponded"));
    bench.restart_after_stop();
    // Its message is not open: the interface hears of it all the same, before and after.
    let waits = |card: &Invitation| matches!(card.progress, AnswerProgress::Waiting { .. });
    bench.card(waits).await;
    let card = bench.card(over).await;
    assert_eq!(reason(card), ProblemReason::ProposalPassed);
    assert_eq!(bench.fake.asked(MAYBE), 0);
    assert_eq!(bench.store.pending_answers().await.unwrap(), Vec::new());
}

#[tokio::test]
async fn another_time_is_proposed_only_where_it_can_be() {
    let whole_days = json!({
        "isAllDay": true,
        "start": {"dateTime": "2099-12-17T00:00:00.0000000", "timeZone": "UTC"},
        "end": {"dateTime": "2099-12-18T00:00:00.0000000", "timeZone": "UTC"},
    });
    for change in [
        json!({"allowNewTimeProposals": false}),
        json!({"type": "occurrence", "seriesMasterId": "s"}),
        json!({"type": "exception", "seriesMasterId": "s"}),
        json!({"type": "seriesMaster"}),
        json!({"isOrganizer": true}),
        json!({"responseRequested": false}),
        whole_days,
    ] {
        let mut bench = Bench::new().await;
        let mut not_open = event("notResponded");
        for (name, value) in change.as_object().unwrap() {
            not_open[name] = value.clone();
        }
        invite(&bench.fake, &not_open);
        bench.fake.json("/calendarView", &json!({"value": []}));
        takes_maybe(&bench);
        let id = bench
            .message("m", |message| {
                message.meeting = Some(MeetingMessage::Request);
            })
            .await;
        bench.open(id);
        let card = bench.card(|_| true).await;
        assert!(!card.can_propose, "{change}");
        bench.send(propose(id, InvitationAnswer::Tentative));
        let card = bench.card(|_| true).await;
        if card.can_answer {
            assert!(matches!(card.progress, AnswerProgress::Failed(_)));
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(bench.fake.asked(MAYBE), 0, "{change}");
    }
    // Never with an acceptance, and never backwards.
    let mut bench = Bench::new().await;
    let id = invited(&mut bench).await;
    bench.send(propose(id, InvitationAnswer::Accepted));
    let failed = |card: &Invitation| matches!(card.progress, AnswerProgress::Failed(_));
    bench.card(failed).await;
    let (start, end) = another_time();
    bench.send(ReadingCommand::AnswerInvitation {
        message: id,
        answer: InvitationAnswer::Tentative,
        propose: Some((end, start)),
        comment: String::new(),
    });
    bench.card(failed).await;
    assert_eq!(bench.store.pending_answers().await.unwrap(), Vec::new());
}

/// It can still be answered: the organiser may want to know who was there.
#[tokio::test]
async fn a_meeting_that_is_over_has_no_other_time() {
    let mut bench = Bench::new().await;
    let mut over = event("notResponded");
    for (name, hour) in [("start", 13), ("end", 14)] {
        let time = format!("2020-12-17T{hour}:00:00.0000000");
        over[name] = json!({"dateTime": time, "timeZone": "UTC"});
    }
    invite(&bench.fake, &over);
    let id = bench
        .message("m", |message| {
            message.meeting = Some(MeetingMessage::Request);
        })
        .await;
    bench.open(id);
    let card = bench.card(|_| true).await;
    assert!(card.can_answer && !card.can_propose);
}

#[tokio::test]
async fn an_account_of_a_person_proposes_no_other_time() {
    let mut bench = Bench::new().await;
    // The tenant of every personal account.
    let personal = "9188040d-6c67-4c5b-b112-36a304b66dad";
    let account = add_account_of(&bench.store, 3, personal).await;
    let folder = add_folder(&bench.store, account, "inbox", FolderRole::Inbox).await;
    bench
        .mailboxes
        .send_replace(vec![(account, Tokens::default())]);
    invite(&bench.fake, &event("notResponded"));
    let mut message = remote("m", 1);
    message.meeting = Some(MeetingMessage::Request);
    let id = put(&bench.store, folder, message).await;
    bench.open(id);
    let card = bench.card(|_| true).await;
    assert!(card.can_answer && !card.can_propose);
}

/// Somebody's answer to the user's own meeting, as Microsoft documents it.
fn answered_with(fake: &Fake, change: impl FnOnce(&mut Value)) {
    let time = |day: u32, hour: u32| {
        let at = format!("2099-12-{day}T{hour}:00:00.0000000");
        json!({"dateTime": at, "timeZone": "UTC"})
    };
    let mut message = html_body("Can you make the next day instead?");
    let mut own = event("organizer");
    own["isOrganizer"] = json!(true);
    for (name, value) in [
        (
            "@odata.type",
            json!("#microsoft.graph.eventMessageResponse"),
        ),
        ("meetingMessageType", json!("meetingTenativelyAccepted")),
        ("startDateTime", time(17, 13)),
        ("endDateTime", time(17, 14)),
        ("location", json!({"displayName": "Room 4"})),
        (
            "proposedNewTime",
            json!({"start": time(18, 13), "end": time(18, 14)}),
        ),
        ("event", own),
    ] {
        message[name] = value;
    }
    change(&mut message);
    fake.json("/messages/m", &message);
}

#[tokio::test]
async fn the_time_somebody_proposes_is_shown_to_read() {
    for (kind, answer) in [
        ("meetingTenativelyAccepted", InvitationAnswer::Tentative),
        ("meetingDeclined", InvitationAnswer::Declined),
    ] {
        let mut bench = Bench::new().await;
        answered_with(&bench.fake, |message| {
            message["meetingMessageType"] = json!(kind);
        });
        let id = bench
            .message("m", |message| {
                message.meeting = Some(MeetingMessage::Response);
            })
            .await;
        bench.open(id);
        let card = bench.card(|_| true).await;
        // It is kept by then.
        bench.quiet(|_| true).await;
        assert_eq!(card.state, InvitationState::Proposal);
        assert_eq!(
            (card.title.as_str(), card.answer),
            ("Q1 planning", Some(answer))
        );
        let (start, end) = another_time();
        assert_eq!(card.time, Some(InvitationTime::Timed { start, end }));
        let day = |at: Timestamp| Timestamp::from_unix_millis(at.unix_millis() - 86_400_000);
        let (start, end) = (day(start), day(end));
        assert_eq!(card.instead_of, Some(InvitationTime::Timed { start, end }));
        assert!(!card.can_answer && !card.can_propose);
        // Without a connection as well.
        bench.stop().await;
        bench.tokens().problem(Some(TokenProblem::Offline));
        bench.restart_after_stop();
        bench.open(id);
        assert_eq!(bench.card(|_| true).await, card);
    }
}

#[tokio::test]
async fn an_answer_without_another_time_has_no_card() {
    for change in [
        json!({"proposedNewTime": null}),
        json!({"proposedNewTime": {"start": {"dateTime": "soon"}}}),
        json!({"meetingMessageType": "meetingAccepted"}),
    ] {
        let mut bench = Bench::new().await;
        answered_with(&bench.fake, |message| {
            for (name, value) in change.as_object().unwrap() {
                message[name] = value.clone();
            }
        });
        let id = bench
            .message("m", |message| {
                message.meeting = Some(MeetingMessage::Response);
            })
            .await;
        bench.open(id);
        bench.html(id).await;
        bench
            .quiet(|event| !matches!(event, ReadingEvent::Invitation { .. }))
            .await;
    }
}

#[tokio::test]
async fn an_answer_that_may_have_arrived_is_asked_for_and_not_repeated() {
    let mut bench = Bench::new().await;
    let id = invited(&mut bench).await;
    // The server fails after it did it.
    accepts(
        &bench,
        error(500, "InternalServerError").set_delay(Duration::from_millis(200)),
    );
    bench.send(answer(id, InvitationAnswer::Accepted));
    bench
        .card(|card| card.progress == AnswerProgress::Sending)
        .await;
    bench.fake.json(EVENT, &event("notResponded"));
    bench.until_asked(ACCEPT).await;
    bench.fake.json(EVENT, &event("accepted"));
    assert_eq!(bench.find(is_sent).await, InvitationAnswer::Accepted);
    assert_eq!(bench.fake.asked(ACCEPT), 1);

    // It did not, or nobody can tell: that is what the card says, and the user can answer again.
    let mut bench = Bench::new().await;
    let id = invited(&mut bench).await;
    accepts(&bench, error(500, "InternalServerError"));
    bench.send(answer(id, InvitationAnswer::Accepted));
    let card = bench.card(over).await;
    assert_eq!(
        (card.progress, card.can_answer),
        (AnswerProgress::Unknown, true)
    );
    assert_eq!(bench.fake.asked(ACCEPT), 1);
    assert_eq!(bench.store.pending_answers().await.unwrap(), Vec::new());
}

#[tokio::test]
async fn answers_wait_for_the_connection_and_survive_a_restart() {
    let mut bench = Bench::with(|config| config.retry_after = Duration::from_hours(1)).await;
    let id = invited(&mut bench).await;
    accepts(&bench, ResponseTemplate::new(202));
    bench.tokens().problem(Some(TokenProblem::Offline));
    bench.send(answer(id, InvitationAnswer::Accepted));
    let delayed =
        |card: &Invitation| matches!(card.progress, AnswerProgress::Waiting { delayed: true, .. });
    bench.card(delayed).await;
    bench.restart().await;
    assert_eq!(bench.store.pending_answers().await.unwrap().len(), 1);
    bench.tokens().problem(None);
    assert_eq!(bench.find(is_sent).await, InvitationAnswer::Accepted);
    assert_eq!(bench.fake.asked(ACCEPT), 1);
}

#[tokio::test]
async fn quitting_sends_what_waits() {
    let mut bench = Bench::with(|config| config.answer_delay = Duration::from_hours(1)).await;
    let id = invited(&mut bench).await;
    accepts(&bench, ResponseTemplate::new(202));
    bench.send(answer(id, InvitationAnswer::Accepted));
    bench.stop().await;
    assert_eq!(bench.fake.asked(ACCEPT), 1);
    assert_eq!(bench.store.pending_answers().await.unwrap(), Vec::new());
}

#[tokio::test]
async fn an_answer_that_was_on_the_wire_in_a_crash_is_asked_for_first() {
    let mut bench = Bench::new().await;
    let id = invited(&mut bench).await;
    accepts(&bench, ResponseTemplate::new(202));
    bench.stop().await;
    let past = Timestamp::from_unix_millis(1);
    let pending = PendingAnswer {
        account: bench.account(),
        event: "e".parse().unwrap(),
        message: id,
        answer: InvitationAnswer::Accepted,
        before: None,
        propose: None,
        comment: String::new(),
        due_at: past,
        asked_at: Some(past),
    };
    bench.store.put_answer(pending).await.unwrap();
    bench.fake.json(EVENT, &event("accepted"));
    let (inputs, events, hub) = start(
        &bench.config,
        &bench.store,
        &bench.clients,
        (&bench.mailboxes, &bench.network, &bench.settings),
        bench.desk.clone(),
        (bench.locks.clone(), None, None),
        (None, &bench.key_news),
    );
    (bench.inputs, bench.events, bench.hub) = (inputs, events, hub);
    assert_eq!(bench.find(is_sent).await, InvitationAnswer::Accepted);
    assert_eq!(bench.fake.asked(ACCEPT), 0);
}

#[tokio::test]
async fn a_refused_answer_and_a_meeting_that_went_say_so() {
    let mut bench = Bench::new().await;
    let id = invited(&mut bench).await;
    accepts(&bench, error(400, "ErrorInvalidRequest"));
    bench.send(answer(id, InvitationAnswer::Accepted));
    let card = bench.card(over).await;
    assert!(matches!(card.progress, AnswerProgress::Failed(_)));
    assert!(card.can_answer);
    bench
        .fake
        .serve("GET", EVENT, error(404, "ErrorItemNotFound"));
    bench.send(answer(id, InvitationAnswer::Accepted));
    bench
        .card(|card| card.progress == AnswerProgress::Sending)
        .await;
    match bench.card(over).await.progress {
        AnswerProgress::Failed(problem) => assert_eq!(problem.reason, ProblemReason::NotFound),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn only_a_cancelled_meeting_leaves_the_calendar() {
    let mut bench = Bench::new().await;
    let id = invited(&mut bench).await;
    bench
        .fake
        .serve("DELETE", EVENT, ResponseTemplate::new(204));
    bench.send(ReadingCommand::RemoveFromCalendar { message: id });
    bench.card(|_| true).await;
    let mut cancelled = event("accepted");
    cancelled["isCancelled"] = json!(true);
    invite(&bench.fake, &cancelled);
    bench.open(id);
    let state = |in_calendar| InvitationState::Cancelled { in_calendar };
    bench.card(|card| card.state == state(true)).await;
    assert_eq!(bench.fake.asked("DELETE /events/e"), 0);
    bench.send(ReadingCommand::RemoveFromCalendar { message: id });
    bench.card(|card| card.state == state(false)).await;
    assert_eq!(bench.fake.asked("DELETE /events/e"), 1);
}

#[tokio::test]
async fn the_calendar_is_told_for_another_time() {
    let mut bench = Bench::new().await;
    let id = invited(&mut bench).await;
    let day = Timestamp::from_unix_millis(4_101_148_800_000); // 2099-12-17 00:00 UTC
    let query = |until| ReadingCommand::QueryCalendar {
        request: 7,
        message: id,
        from: day,
        until: Timestamp::from_unix_millis(until),
    };
    let calendar = |event| match event {
        ReadingEvent::Calendar { request: 7, busy } => Some(busy),
        _ => None,
    };
    bench.send(query(day.unix_millis() + 86_400_000));
    let busy = bench.find(calendar).await.unwrap();
    assert_eq!(busy.len(), 1);
    bench.send(query(0));
    assert!(bench.find(calendar).await.is_err());
}

// ----- Accounts -----

#[tokio::test]
async fn an_account_that_goes_takes_everything_of_its_own_and_nothing_else() {
    let mut bench = Bench::new().await;
    let other = add_account(&bench.store, 2).await;
    let folder = add_folder(&bench.store, other, "inbox", FolderRole::Inbox).await;
    let both = vec![
        (bench.account(), bench.tokens()),
        (other, Tokens::default()),
    ];
    bench.mailboxes.send_replace(both.clone());
    let id = with_files(
        &mut bench,
        &json!([file("a", "a.txt", 1), file("b", "b.txt", 1)]),
    )
    .await;
    bench.fake.content("m", "a", b"a");
    bench.send(open_file(id, "a"));
    assert_eq!(bench.file().await, FileState::Opened);
    let slow = bytes_answer(b"b").set_delay(Duration::from_secs(5));
    bench
        .fake
        .serve("GET", "/messages/m/attachments/b/$value", slow);
    let to = bench.dir.path().join("b.txt");
    bench.send(ReadingCommand::SaveAttachment {
        file: file_id(id, "b"),
        to: to.clone(),
    });
    // Its body is on the way too.
    let loading = ResponseTemplate::new(200).set_body_json(html_body("x"));
    let loading = loading.set_delay(Duration::from_secs(5));
    bench.fake.serve("GET", "/messages/late", loading);
    let late = bench.message("late", |_| {}).await;
    let pane = bench.open(late);
    bench.shown().await;
    bench.mailboxes.send_replace(vec![both[1].clone()]);
    let gone = |event| match event {
        ReadingEvent::Gone { pane } => Some(pane),
        _ => None,
    };
    assert_eq!(bench.find(gone).await, pane);
    bench.quiet(|_| false).await;
    assert_eq!(copies(&bench), 0);
    assert!(!to.exists());
    let pane = bench.open(id);
    assert_eq!(bench.find(gone).await, pane);
    // The other account's message of the same id has its own body.
    bench.fake.html("m", "theirs");
    let theirs = put(&bench.store, folder, remote("m", 1)).await;
    bench.open(theirs);
    assert!(bench.html(theirs).await.message.body().contains("theirs"));
    bench.stop().await;
}

#[test]
fn free_is_what_nothing_in_the_calendar_overlaps() {
    let at = Timestamp::from_unix_millis;
    let busy = |title: &str, start, end, tentative| BusyTime {
        title: title.to_owned(),
        start: at(start),
        end: at(end),
        all_day: false,
        tentative,
    };
    let calendar = [
        busy("perhaps", 10, 30, true),
        busy("stand-up", 20, 30, false),
        busy("lunch", 40, 50, false),
    ];
    let among = |start, end| match Availability::among(&calendar, at(start), at(end)) {
        Availability::Conflicts(with) => with.into_iter().map(|busy| busy.title).collect(),
        Availability::Free => vec!["free".to_owned()],
        Availability::Unknown => Vec::new(),
    };
    // One that ends when the other starts leaves room; what is certain is said first.
    assert_eq!(among(30, 40), ["free"]);
    assert_eq!(among(0, 10), ["free"]);
    assert_eq!(among(0, 60), ["stand-up", "lunch", "perhaps"]);
    assert_eq!(among(12, 13), ["perhaps"]);
    assert_eq!(among(9, 3), Vec::<String>::new());
}

#[test]
fn nothing_said_of_a_message_reaches_a_log() {
    let id = MessageId::from_raw(1).unwrap();
    let url = "https://secret.example/".to_owned();
    let to = PathBuf::from("/home/secret/plan.pdf");
    let texts = [
        format!(
            "{:?}",
            ReadingEvent::LinkFailed {
                pane: PaneId(1),
                message: id,
                url
            }
        ),
        format!("{:?}", FileState::Saved(to.clone())),
        format!(
            "{:?}",
            ReadingCommand::SaveAttachment {
                file: file_id(id, "a"),
                to
            }
        ),
    ];
    for text in texts {
        assert!(!text.contains("secret"), "{text}");
    }
}

#[test]
fn without_mail_every_question_is_answered() {
    let (tx, rx) = mpsc::unbounded_channel();
    let (sink, mut events) = (EventSink::new(tx), Events::new(rx));
    let id = MessageId::from_raw(1).unwrap();
    let target = ReadingTarget::Message(id);
    let folder = PathBuf::from("/tmp");
    let now = Timestamp::now();
    let query = ReadingCommand::QueryCalendar {
        request: 1,
        message: id,
        from: now,
        until: now,
    };
    for command in [
        ReadingCommand::Open {
            pane: PaneId(1),
            target,
        },
        open_file(id, "a"),
        ReadingCommand::SaveAllAttachments {
            message: id,
            folder,
        },
        query,
    ] {
        answer_without_mail(&command, &sink);
        assert!(events.try_recv().is_some(), "{command:?}");
    }
    answer_without_mail(&ReadingCommand::QueryAllowedSenders, &sink);
    let nobody = Event::Reading(ReadingEvent::AllowedSenders(Vec::new()));
    assert_eq!(events.try_recv(), Some(nobody));
    answer_without_mail(&ReadingCommand::Close { pane: PaneId(1) }, &sink);
    assert!(events.try_recv().is_none());
}
