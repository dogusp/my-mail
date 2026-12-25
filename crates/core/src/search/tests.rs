//! The hub over a real store, with a fake Microsoft Graph (`wiremock`, on this computer).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use my_mail_auth::AccessToken;
use my_mail_graph::{
    AccessTokens, GraphConfig, GraphEndpoint, RetryPolicy, TokenProblem, TokenUnavailable,
};
use my_mail_imap::Pipes;
use my_mail_model::{
    AccountId, AppRegistration, Capabilities, ClaimedAddress, Classification, DeltaCursor,
    DisplayName, Encryption, FlagStatus, FolderId, FolderName, FolderRole, IdentityKey, Importance,
    MailServer, Mailbox as Person, MessageId, NewAccount, ObjectId, Preview, RemoteFolder,
    RemoteMessage, SUMMARY_RECIPIENTS, Subject, Timestamp,
};
use my_mail_net::TlsClient;
use my_mail_provider::imap::AnyCredentials;
use my_mail_search::{DateOrder, Query, Weekday};
use my_mail_store::{FolderChange, FolderPage, MessageChange, MessagePage, SearchOrder};
use serde_json::{Value, json};
use tokio::task::JoinHandle;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate, matchers};

use super::server::Plan;
use super::*;
use crate::Events;
use crate::accounts::tests::imap_server::{self, Trick};
use crate::accounts::tokens::Reached;
use crate::mail::At;
use crate::reading::{ProblemReason, ReadMessage};
use crate::test_server::own_server;

const PATIENCE: Duration = Duration::from_secs(20);

/// 1 December 2026, 00:00 UTC, in seconds; the messages come a minute after each other.
const START: i64 = 1_796_083_200;

/// So that nothing in a test waits long.
pub(super) const QUICK: indexer::Pace = indexer::Pace {
    between: Duration::from_millis(1),
    idle: Duration::from_millis(20),
    retry: Duration::from_millis(20),
};

// ----- The stored mail -----

pub(super) async fn add_account(store: &Store, number: u8) -> AccountId {
    let mut bytes = [0x44; 16];
    bytes[15] = number;
    let new = NewAccount::microsoft(
        IdentityKey {
            tenant_id: "11111111-2222-4333-8444-555555555555".parse().unwrap(),
            object_id: ObjectId::from_bytes(bytes).unwrap(),
        },
        format!("user{number}@example.com").parse().unwrap(),
        DisplayName::new(&format!("User {number}")),
        AppRegistration::MyMail,
    );
    store.add_account(new).await.unwrap().id
}

pub(super) async fn add_folder(store: &Store, account: AccountId, name: &str) -> FolderId {
    let page = FolderPage {
        changes: vec![FolderChange::Upsert(RemoteFolder {
            server_id: name.parse().unwrap(),
            parent: None,
            name: FolderName::new(name),
            role: if name == "Inbox" {
                FolderRole::Inbox
            } else {
                FolderRole::Regular
            },
            unread: 0,
            total: 0,
            hidden: false,
        })],
        cursor: DeltaCursor::Next("folders".parse().unwrap()),
    };
    store.apply_folder_page(account, page).await.unwrap().added[0]
}

fn person(name: &str) -> Person {
    Person {
        name: DisplayName::new(name),
        address: ClaimedAddress::new(&format!("{}@example.com", name.to_lowercase())),
    }
}

pub(super) fn mail(id: &str, minute: i64, subject: &str) -> RemoteMessage {
    let received_at = Timestamp::from_unix_millis((START + minute * 60) * 1000);
    RemoteMessage {
        server_id: id.parse().unwrap(),
        conversation: None,
        from: Some(person("Nadia")),
        sender: None,
        to: vec![person("Reader")],
        cc: Vec::new(),
        subject: Subject::new(subject),
        preview: Preview::new("Hello"),
        received_at,
        sent_at: Some(received_at),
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

pub(super) async fn write(
    store: &Store,
    folder: FolderId,
    messages: Vec<RemoteMessage>,
) -> Vec<MessageId> {
    let page = MessagePage {
        changes: messages.into_iter().map(MessageChange::Upsert).collect(),
        cursor: DeltaCursor::Done("delta".parse().unwrap()),
    };
    let applied = store.apply_message_page(folder, page).await.unwrap();
    [applied.added, applied.changed].concat()
}

// ----- The mailbox -----

/// What the fake Graph answers, by the path after `/v1.0/me`. Everything else is a 404.
#[derive(Clone, Default)]
struct Fake {
    answers: Arc<Mutex<HashMap<String, ResponseTemplate>>>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Respond for Fake {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let path = request.url.path().trim_start_matches("/v1.0/me").to_owned();
        let search = request
            .url
            .query_pairs()
            .find(|(name, _)| name == "$search")
            .map(|(_, value)| format!(" {value}"))
            .unwrap_or_default();
        self.asked.lock().unwrap().push(format!("{path}{search}"));
        let answer = self.answers.lock().unwrap().get(&path).cloned();
        answer.unwrap_or_else(|| error(404, "ErrorItemNotFound"))
    }
}

impl Fake {
    fn serve(&self, path: &str, answer: ResponseTemplate) {
        self.answers.lock().unwrap().insert(path.to_owned(), answer);
    }

    fn finds(&self, path: &str, messages: &[Value]) {
        self.serve(
            path,
            ResponseTemplate::new(200).set_body_json(json!({ "value": messages })),
        );
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

fn error(status: u16, code: &str) -> ResponseTemplate {
    ResponseTemplate::new(status)
        .set_body_json(json!({"error": {"code": code, "message": "Synthetic."}}))
}

fn found(id: &str, folder: &str, minute: i64, subject: &str) -> Value {
    let time = jiff::Timestamp::from_second(START + minute * 60).unwrap();
    json!({
        "id": id, "subject": subject, "bodyPreview": format!("About the {subject} today"),
        "receivedDateTime": time.to_string(), "isRead": true, "parentFolderId": folder,
        "from": {"emailAddress": {"name": "Omar", "address": "omar@example.com"}},
    })
}

/// A mail server on this computer, over pipes.
#[derive(Clone)]
pub(crate) struct Spot(Reached, AnyCredentials);

impl Spot {
    pub(crate) async fn of(fake: &imap_server::Fake) -> Self {
        let mut server = imap_server::Fake::server(143);
        let pipes = fake.clone();
        server.pipes = Some(Pipes::new(move || {
            let (client, server) = tokio::io::duplex(256 * 1024);
            tokio::spawn(pipes.clone().serve(server));
            client
        }));
        let kept = |host: &str, port: u16| {
            let port = port.try_into().unwrap();
            MailServer::new(host, port, Encryption::Tls, imap_server::USER).unwrap()
        };
        let reached = Reached {
            server,
            tls: TlsClient::load().await.unwrap(),
            kept: kept("imap.example.org", 993),
            outgoing: my_mail_smtp::Server {
                host: my_mail_net::Host::new("smtp.example.org").unwrap(),
                port: 465,
                security: my_mail_smtp::Security::Tls,
                reach: my_mail_net::Reach::Internet,
                trust: my_mail_net::Trust::default(),
            },
            outgoing_kept: kept("smtp.example.org", 465),
            can: Capabilities::IMAP,
        };
        let passwords = imap_server::Passwords::new(&[imap_server::PASSWORD]);
        Self(reached, AnyCredentials::new(Arc::new(passwords)))
    }

    pub(crate) fn at(&self) -> At {
        At::Server(Box::new(self.0.clone()), self.1.clone())
    }
}

#[derive(Clone, Default)]
struct Tokens {
    /// Microsoft's when there is none.
    server: Option<Spot>,
    problem: Arc<Mutex<Option<TokenProblem>>>,
    refused: Arc<Mutex<u32>>,
}

impl AccessTokens for Tokens {
    fn access_token(&self) -> impl Future<Output = Result<AccessToken, TokenUnavailable>> + Send {
        let problem = *self.problem.lock().unwrap();
        std::future::ready(match problem {
            Some(problem) => Err(TokenUnavailable::new(problem, "synthetic")),
            None => Ok(AccessToken::new(
                "synthetic".to_owned(),
                std::time::SystemTime::now() + Duration::from_hours(1),
            )),
        })
    }

    fn reject(&self, _refused: &AccessToken) -> impl Future<Output = ()> + Send {
        std::future::ready(())
    }
}

impl Mailbox for Tokens {
    fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.refused, &other.refused)
    }

    fn refused(&self, _claims: Option<String>) {
        *self.refused.lock().unwrap() += 1;
    }

    fn at(&self) -> At {
        match &self.server {
            None => At::Microsoft,
            Some(spot) => spot.at(),
        }
    }
}

// ----- The hub -----

struct Bench {
    fake: Fake,
    _server: MockServer,
    store: Store,
    accounts: Vec<AccountId>,
    tokens: Vec<Tokens>,
    clients: Clients<Tokens>,
    mailboxes: watch::Sender<Mailboxes<Tokens>>,
    network: watch::Sender<Connectivity>,
    settings: watch::Sender<Settings>,
    inputs: mpsc::UnboundedSender<Input>,
    events: Events,
    hub: JoinHandle<()>,
    last: u64,
    directory: tempfile::TempDir,
}

impl Bench {
    /// With so many accounts, each with an Inbox.
    async fn new(accounts: u8) -> (Self, Vec<FolderId>) {
        Self::patient(accounts, PATIENCE).await
    }

    /// The same, and nobody waits longer than so for a server.
    async fn patient(accounts: u8, patience: Duration) -> (Self, Vec<FolderId>) {
        let fake = Fake::default();
        let server = own_server().await;
        Mock::given(matchers::any())
            .respond_with(fake.clone())
            .mount(&server)
            .await;
        let base = format!("{}/v1.0", server.uri()).parse().unwrap();
        let graph = GraphConfig::default()
            .with_endpoint(GraphEndpoint::at(base).unwrap())
            .with_retry(RetryPolicy::new(
                1,
                Duration::from_millis(5),
                Duration::from_millis(50),
            ));
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).await.unwrap();
        let (mut ids, mut tokens, mut inboxes) = (Vec::new(), Vec::new(), Vec::new());
        for number in 1..=accounts {
            let id = add_account(&store, number).await;
            inboxes.push(add_folder(&store, id, "Inbox").await);
            ids.push(id);
            tokens.push(Tokens::default());
        }
        let boxes = ids.iter().copied().zip(tokens.iter().cloned()).collect();
        let mailboxes = watch::Sender::new(boxes);
        let network = watch::Sender::new(Connectivity::Unknown);
        let settings = watch::Sender::new(Settings::default());
        let (tx, rx) = mpsc::unbounded_channel();
        let clients = Clients::new(graph, store.clone());
        let opened = open(Parts {
            store: store.clone(),
            clients: clients.clone(),
            mailboxes: mailboxes.subscribe(),
            network: network.subscribe(),
            settings: settings.subscribe(),
            pace: Pace {
                refresh: Duration::from_millis(10),
                patience,
                indexer: QUICK,
            },
            events: EventSink::new(tx),
        });
        let bench = Self {
            fake,
            _server: server,
            store,
            accounts: ids,
            tokens,
            clients,
            mailboxes,
            network,
            settings,
            inputs: opened.inputs,
            events: Events::new(rx),
            hub: tokio::spawn(opened.run),
            last: 0,
            directory,
        };
        (bench, inboxes)
    }

    /// From now on this account's mail is at `fake`.
    async fn put_at(&mut self, account: usize, fake: &imap_server::Fake) {
        let tokens = Tokens {
            server: Some(Spot::of(fake).await),
            ..Tokens::default()
        };
        let client = self
            .clients
            .mailbox(self.accounts[account], &tokens)
            .unwrap();
        // What the sync says before anything is asked.
        let named = |token: &str, path: &str| (token.parse().unwrap(), path.to_owned());
        client.paths().unwrap().renew(HashMap::from([
            named("Inbox", "m2f:t:INBOX"),
            named("Archive", "m2f:t:Archive"),
            named("Trash", "m2f:t:Trash"),
            named("Drafts", "m2f:t:Drafts"),
        ]));
        self.tokens[account] = tokens.clone();
        self.mailboxes
            .send_modify(|boxes| boxes[account].1 = tokens);
    }

    /// Looks at these rows.
    fn look_at(&self, search: SearchId, first: u32, count: u32) {
        self.send(SearchCommand::RequestRows {
            search,
            first,
            count,
        });
    }

    /// Writes messages and waits until they can be found.
    async fn write(&self, folder: FolderId, messages: Vec<RemoteMessage>) -> Vec<MessageId> {
        let ids = write(&self.store, folder, messages).await;
        let indexed = async {
            while self.store.waiting_to_be_indexed().await.unwrap() > 0 {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        };
        tokio::time::timeout(PATIENCE, indexed).await.unwrap();
        ids
    }

    fn send(&self, command: SearchCommand) {
        self.inputs.send(Input::Command(command)).unwrap();
    }

    fn search(&mut self, text: &str) -> SearchId {
        self.search_by(text, SearchOrder::Newest)
    }

    fn search_by(&mut self, text: &str, order: SearchOrder) -> SearchId {
        self.last += 1;
        let id = SearchId(self.last);
        self.send(SearchCommand::Search(SearchRequest {
            id,
            text: text.to_owned(),
            order,
            date_order: DateOrder::DayFirst,
            week_start: Weekday::Monday,
        }));
        id
    }

    async fn next(&mut self) -> SearchEvent {
        let event = tokio::time::timeout(PATIENCE, self.events.recv())
            .await
            .expect("the hub says nothing")
            .expect("the hub is gone");
        match event {
            Event::Search(event) => event,
            other => panic!("{}", other.kind()),
        }
    }

    /// The next results that are as wanted; those before are passed over.
    async fn results(&mut self, wanted: impl Fn(&SearchResults) -> bool) -> SearchResults {
        loop {
            if let SearchEvent::Results(results) = self.next().await
                && wanted(&results)
            {
                return results;
            }
        }
    }

    async fn rows(&mut self, search: SearchId) -> Vec<ResultRow> {
        self.send(SearchCommand::RequestRows {
            search,
            first: 0,
            count: 50,
        });
        self.next_rows().await
    }

    async fn next_rows(&mut self) -> Vec<ResultRow> {
        loop {
            if let SearchEvent::Rows { rows, .. } = self.next().await {
                return rows;
            }
        }
    }

    async fn recents(&mut self) -> Vec<String> {
        loop {
            if let SearchEvent::Recents(recents) = self.next().await {
                return recents;
            }
        }
    }

    /// Everything that is told in a while.
    async fn told_in(&mut self, time: Duration) -> Vec<&'static str> {
        let mut told = Vec::new();
        while let Ok(Some(event)) = tokio::time::timeout(time, self.events.recv()).await {
            told.push(event.kind());
        }
        told
    }
}

fn subjects(rows: &[ResultRow]) -> Vec<String> {
    rows.iter()
        .map(|row| match row {
            ResultRow::Stored(row) => row.message.subject.as_str().to_owned(),
            ResultRow::OnServer(row) => format!("server: {}", row.message.subject.as_str()),
        })
        .collect()
}

fn sorted(mut accounts: Vec<AccountId>) -> Vec<AccountId> {
    accounts.sort_unstable();
    accounts
}

/// The accounts that gave only a part, once all have answered.
fn cut(results: &SearchResults) -> Option<Vec<AccountId>> {
    match &results.server {
        ServerSearch::Done { cut, .. } => Some(cut.clone()),
        _ => None,
    }
}

fn is_done(results: &SearchResults) -> bool {
    matches!(results.server, ServerSearch::Done { .. })
}

#[test]
fn a_message_of_the_server_can_be_shown_before_it_is_here() {
    let own = "Alex@Example.com";
    let mut message = mail("old", 5, "Old order");
    let from = Person {
        name: DisplayName::new("billing@example.org"),
        address: ClaimedAddress::new("mara@example.com"),
    };
    message.from = Some(from);
    message.to = vec![message.from.clone().unwrap(); SUMMARY_RECIPIENTS + 2];
    let account = AccountId::random();
    let mut found = ServerMessage {
        account,
        message,
        folder: Some((FolderName::new("Drafts"), FolderRole::Drafts)),
        snippet: None,
    };
    let read = ReadMessage::on_server(&found, own).unwrap();
    assert_eq!(
        (read.message.account, &read.message.subject),
        (account, &found.message.subject)
    );
    assert_eq!(read.message.server_id, found.message.server_id);
    assert_eq!(read.to.len(), SUMMARY_RECIPIENTS + 2);
    assert_eq!(read.message.to.len(), SUMMARY_RECIPIENTS);
    assert_eq!(read.message.to_count as usize, SUMMARY_RECIPIENTS + 2);
    assert_eq!(
        (read.folder_role, read.own),
        (FolderRole::Drafts, vec!["alex@example.com".to_owned()])
    );
    // What its sender claims to be is said here too, and nothing is offered that needs the message.
    assert_eq!(read.name_claims.as_deref(), Some("billing@example.org"));
    assert!(read.open && !read.pictures_allowed && !read.can_always_show_pictures);
    found.folder = None;
    let read = ReadMessage::on_server(&found, own).unwrap();
    assert_eq!(read.folder_role, FolderRole::Regular);
}

#[tokio::test]
async fn what_is_typed_is_found_with_people_and_rows() {
    let (mut bench, inboxes) = Bench::new(1).await;
    let ids = bench
        .write(
            inboxes[0],
            vec![
                mail("a", 0, "Budget one"),
                mail("b", 1, "Lunch"),
                mail("c", 2, "Budget two, budget"),
            ],
        )
        .await;
    let search = bench.search("budget");
    // Asked before the results are there: they come with them.
    let rows = bench.rows(search).await;
    assert_eq!(subjects(&rows), ["Budget two, budget", "Budget one"]);
    assert_eq!(rows[0].key(), ResultKey::Stored(ids[2]));

    let search = bench.search("nadia");
    let results = bench.results(|results| results.search == search).await;
    assert_eq!((results.here, results.on_server), (3, 0));
    assert!(!results.more_here);
    assert_eq!(results.people.len(), 1);
    assert_eq!(results.people[0].messages, 3);
    assert_eq!(results.waiting, 0);
    assert_eq!(results.server, ServerSearch::Ready);
    // The texts are kept three months, and this mail may be older or newer than that by now.
    assert!(results.back_to.unwrap() >= Timestamp::from_unix_millis(START * 1000));

    let search = bench.search_by("budget", SearchOrder::Best);
    let results = bench.results(|results| results.search == search).await;
    assert_eq!(results.here, 2);
    let search = bench.search("is:unread");
    let results = bench.results(|results| results.search == search).await;
    assert_eq!(results.here, 0);
    assert_eq!(results.server, ServerSearch::Unavailable);
}

#[tokio::test]
async fn nothing_is_told_of_a_search_that_another_replaced() {
    let (mut bench, inboxes) = Bench::new(1).await;
    bench.write(inboxes[0], vec![mail("a", 0, "Budget")]).await;
    for text in ["b", "bu", "bud", "budg"] {
        bench.search(text);
    }
    let last = bench.search("budget");
    match bench.next().await {
        SearchEvent::Results(results) => assert_eq!(results.search, last),
        other => panic!("{other:?}"),
    }
    // What is asked for an old one is not answered either.
    let old = SearchId(1);
    bench.send(SearchCommand::RequestRows {
        search: old,
        first: 0,
        count: 5,
    });
    bench.send(SearchCommand::SearchServer { search: old });
    bench.send(SearchCommand::RequestChoices {
        search: old,
        of: ChoicesOf::From,
    });
    bench.send(SearchCommand::Open {
        search: old,
        result: ResultKey::Stored(MessageId::from_raw(1).unwrap()),
    });
    bench.send(SearchCommand::Close { search: old });
    assert_eq!(
        bench.told_in(Duration::from_millis(200)).await,
        [] as [&str; 0]
    );
    assert_eq!(bench.fake.asked(), [] as [String; 0]);
}

#[tokio::test]
async fn results_follow_the_mail() {
    let (mut bench, inboxes) = Bench::new(1).await;
    bench.write(inboxes[0], vec![mail("a", 0, "Budget")]).await;
    let search = bench.search("budget");
    assert_eq!(bench.rows(search).await.len(), 1);
    // One more comes, and what is looked at is read again.
    bench
        .write(inboxes[0], vec![mail("b", 1, "Budget again")])
        .await;
    let results = bench.results(|results| results.here == 2).await;
    assert!(results.revision > 0);
    assert_eq!(
        subjects(&bench.next_rows().await),
        ["Budget again", "Budget"]
    );
    // The same rows, but one shows something else.
    let mut unread = mail("a", 0, "Budget");
    unread.read = false;
    bench.write(inboxes[0], vec![unread]).await;
    let rows = bench.next_rows().await;
    let ResultRow::Stored(row) = &rows[1] else {
        panic!("{rows:?}");
    };
    assert!(!row.message.read);
    // Mail that has nothing to do with it is not told.
    bench.write(inboxes[0], vec![mail("c", 2, "Lunch")]).await;
    assert_eq!(
        bench.told_in(Duration::from_millis(300)).await,
        [] as [&str; 0]
    );
}

#[tokio::test]
async fn the_server_adds_what_is_not_here() {
    let (mut bench, inboxes) = Bench::new(2).await;
    let known = bench
        .write(
            inboxes[0],
            vec![mail("known", 0, "Budget"), mail("text", 1, "Only its text")],
        )
        .await;
    bench.fake.finds(
        "/messages",
        &[
            found("known", "Inbox", 0, "budget"),
            found("text", "Inbox", 1, "budget text"),
            found("old", "Inbox", -900, "budget of old"),
            found("older", "hidden", -1_000, "budget older"),
        ],
    );
    let search = bench.search("budget");
    bench.results(|results| results.here == 1).await;
    bench.send(SearchCommand::SearchServer { search });
    let searching = bench.results(|_| true).await;
    assert_eq!(
        searching.server,
        ServerSearch::Searching {
            accounts: sorted(bench.accounts.clone()),
        }
    );
    let done = bench.results(is_done).await;
    assert_eq!(
        done.server,
        ServerSearch::Done {
            asked: sorted(bench.accounts.clone()),
            cut: Vec::new(),
            failed: Vec::new(),
            left_out: Vec::new(),
        }
    );
    // Both accounts share the fake server; the second has none of the four here.
    assert_eq!((done.here, done.on_server), (1, 3 + 4));
    assert_eq!(
        bench.fake.asked(),
        ["/messages \"budget*\"", "/messages \"budget*\""]
    );
    let rows = bench.rows(search).await;
    assert_eq!(subjects(&rows)[0], "Budget");
    assert!(
        rows.iter()
            .any(|row| row.key() == ResultKey::Stored(known[1]))
    );
    let old = rows
        .iter()
        .find_map(|row| match row {
            ResultRow::OnServer(row)
                if row.account == bench.accounts[0] && row.message.server_id.as_str() == "old" =>
            {
                Some(row)
            }
            _ => None,
        })
        .unwrap();
    assert_eq!(
        old.folder,
        Some((FolderName::new("Inbox"), FolderRole::Inbox))
    );
    let snippet = old.snippet.as_ref().unwrap();
    assert_eq!(&snippet.text[snippet.matches[0].clone()], "budget");
    // Asked again, it has nothing to do.
    bench.send(SearchCommand::SearchServer { search });
    assert_eq!(
        bench.told_in(Duration::from_millis(200)).await,
        [] as [&str; 0]
    );
    assert_eq!(bench.fake.asked().len(), 2);
}

#[tokio::test]
async fn what_the_server_cannot_be_asked_is_left_out_here() {
    let (mut bench, _) = Bench::new(1).await;
    let mut unread = found("unread", "Inbox", -900, "budget");
    unread["isRead"] = json!(false);
    let messages = [unread, found("read", "Inbox", -901, "budget")];
    bench.fake.finds("/mailFolders/Inbox/messages", &messages);
    let search = bench.search("budget is:unread in:inbox");
    bench.send(SearchCommand::SearchServer { search });
    let done = bench.results(is_done).await;
    assert_eq!(done.on_server, 1);
    assert_eq!(
        bench.fake.asked(),
        ["/mailFolders/Inbox/messages \"budget*\""]
    );
}

#[tokio::test]
async fn failures_are_told_by_account_and_only_those_are_asked_again() {
    let (mut bench, _) = Bench::new(3).await;
    bench
        .fake
        .finds("/messages", &[found("old", "Inbox", -900, "budget")]);
    *bench.tokens[1].problem.lock().unwrap() = Some(TokenProblem::Offline);
    *bench.tokens[2].problem.lock().unwrap() = Some(TokenProblem::SignInAgain);
    let search = bench.search("budget");
    bench.send(SearchCommand::SearchServer { search });
    let done = bench.results(is_done).await;
    let ServerSearch::Done { failed, .. } = &done.server else {
        panic!("{done:?}");
    };
    let mut reasons: Vec<_> = failed.iter().map(|(id, p)| (*id, p.reason)).collect();
    let mut expected = vec![
        (bench.accounts[1], ProblemReason::Offline),
        (bench.accounts[2], ProblemReason::SignInAgain),
    ];
    reasons.sort_by_key(|(id, _)| *id);
    expected.sort_by_key(|(id, _)| *id);
    assert_eq!(reasons, expected);
    assert_eq!(done.on_server, 1);
    assert_eq!(*bench.tokens[2].refused.lock().unwrap(), 1);
    assert_eq!(*bench.tokens[1].refused.lock().unwrap(), 0);

    *bench.tokens[1].problem.lock().unwrap() = None;
    *bench.tokens[2].problem.lock().unwrap() = None;
    bench.send(SearchCommand::SearchServer { search });
    let done = bench
        .results(|results| is_done(results) && results.on_server == 3)
        .await;
    assert_eq!(
        done.server,
        ServerSearch::Done {
            asked: sorted(bench.accounts.clone()),
            cut: Vec::new(),
            failed: Vec::new(),
            left_out: Vec::new(),
        }
    );
    assert_eq!(bench.fake.asked().len(), 3);
}

#[tokio::test]
async fn a_busy_or_broken_server_says_so() {
    for (status, code, reason) in [
        (429, "ApplicationThrottled", ProblemReason::Busy),
        (503, "ServiceUnavailable", ProblemReason::NoAnswer),
        (403, "ErrorAccessDenied", ProblemReason::NotAllowed),
        (400, "ErrorInvalid", ProblemReason::Unexpected),
    ] {
        let (mut bench, _) = Bench::new(1).await;
        bench.fake.serve("/messages", error(status, code));
        let search = bench.search("budget");
        bench.send(SearchCommand::SearchServer { search });
        let done = bench.results(is_done).await;
        let ServerSearch::Done { failed, .. } = done.server else {
            unreachable!()
        };
        assert_eq!(failed[0].1.reason, reason, "{status}");
    }
}

/// Fifty of each folder come first; more comes when somebody looks at rows near the end, and only then.
#[tokio::test]
async fn a_long_answer_goes_on_where_somebody_looks() {
    let (mut bench, _) = Bench::new(2).await;
    let fake = imap_server::Fake::with_mails(imap_server::EVERYTHING, 460);
    bench.put_at(1, &fake).await;
    bench
        .fake
        .finds("/messages", &[found("old", "Inbox", -900_000, "hello")]);
    let search = bench.search("hello");
    bench.send(SearchCommand::SearchServer { search });
    let done = bench.results(is_done).await;
    assert_eq!((done.here, done.on_server), (0, 51));
    assert_eq!(
        done.server,
        ServerSearch::Done {
            asked: sorted(bench.accounts.clone()),
            cut: Vec::new(),
            failed: Vec::new(),
            left_out: Vec::new(),
        }
    );
    // Nobody looked at a row yet, and nothing more is asked for.
    assert_eq!(
        bench.told_in(Duration::from_millis(200)).await,
        [] as [&str; 0]
    );
    let asked = fake.count("UID SEARCH");
    bench.look_at(search, 0, 40);
    let done = bench
        .results(|now| is_done(now) && now.on_server > 51)
        .await;
    assert_eq!(done.on_server, 251);
    assert_eq!(fake.count("UID SEARCH"), asked + 1);
    bench.told_in(Duration::from_millis(200)).await;
    assert_eq!(fake.count("UID SEARCH"), asked + 1);
    bench.look_at(search, 190, 40);
    bench
        .results(|now| is_done(now) && now.on_server == 451)
        .await;
    bench.look_at(search, 400, 51);
    let done = bench
        .results(|now| is_done(now) && now.on_server == 461)
        .await;
    // That was all, and Microsoft was asked once.
    assert_eq!(cut(&done), Some(Vec::new()));
    assert_eq!(bench.fake.asked().len(), 1);
    // The oldest is Microsoft's, at the end of both.
    bench.look_at(search, 455, 20);
    let rows = loop {
        let rows = bench.next_rows().await;
        if rows.len() == 6 {
            break rows;
        }
    };
    assert_eq!(subjects(&rows)[5], "server: hello");
}

/// What was found stays when a later part fails, and "Try again" goes on from there.
#[tokio::test]
async fn a_part_that_fails_takes_nothing_away() {
    let (mut bench, _) = Bench::new(1).await;
    let fake = imap_server::Fake::with_mails(imap_server::EVERYTHING, 260);
    bench.put_at(0, &fake).await;
    let search = bench.search("hello");
    bench.send(SearchCommand::SearchServer { search });
    assert_eq!(bench.results(is_done).await.on_server, 50);
    for (trick, reason) in [
        (Trick::Cut, ProblemReason::Offline),
        (
            // Nobody can make sense of it.
            Trick::Say("* ESEARCH (TAG \"{tag}\") UID ALL 0:x\r\n{tag} OK done\r\n".to_owned()),
            ProblemReason::Unexpected,
        ),
    ] {
        fake.trick("UID SEARCH", trick);
        if reason == ProblemReason::Offline {
            bench.look_at(search, 0, 40);
        } else {
            bench.send(SearchCommand::SearchServer { search });
        }
        let failed = |now: &SearchResults| match &now.server {
            ServerSearch::Done { failed, .. } => {
                failed.first().map(|(_, problem)| problem.reason) == Some(reason)
            }
            _ => false,
        };
        let now = bench.results(failed).await;
        assert_eq!(now.on_server, 50, "{reason:?}");
        // Not by itself: whoever looks at other rows does not ask again and again.
        bench.look_at(search, 10, 40);
        bench.told_in(Duration::from_millis(100)).await;
        assert!(fake.state().tricks.is_empty());
    }
    bench.send(SearchCommand::SearchServer { search });
    bench
        .results(|now| is_done(now) && now.on_server >= 250)
        .await;
    bench.look_at(search, 220, 40);
    bench
        .results(|now| is_done(now) && now.on_server == 260)
        .await;
}

/// Who scrolls while there is no connection finds the rest once there is one.
#[tokio::test]
async fn a_long_answer_goes_on_once_there_is_a_connection() {
    let (mut bench, _) = Bench::new(1).await;
    let fake = imap_server::Fake::with_mails(imap_server::EVERYTHING, 60);
    bench.put_at(0, &fake).await;
    let search = bench.search("hello");
    bench.send(SearchCommand::SearchServer { search });
    assert_eq!(bench.results(is_done).await.on_server, 50);
    bench.network.send_replace(Connectivity::Offline);
    let asked = fake.count("UID SEARCH");
    bench.look_at(search, 20, 40);
    bench.told_in(Duration::from_millis(100)).await;
    assert_eq!(fake.count("UID SEARCH"), asked);
    bench.network.send_replace(Connectivity::Online);
    bench
        .results(|now| is_done(now) && now.on_server == 60)
        .await;
}

/// A server that has more and gives nobody the rest is named, and only that one.
#[tokio::test]
async fn a_server_that_gives_only_a_part_is_named() {
    let (mut bench, _) = Bench::new(2).await;
    let fake = imap_server::Fake::with_mails(imap_server::EVERYTHING, 2);
    fake.folder("Archive", |folder| folder.add(&imap_server::mail(9)));
    bench.put_at(1, &fake).await;
    bench
        .fake
        .finds("/messages", &[found("old", "Inbox", -900, "hello")]);
    fake.trick(
        "UID SEARCH",
        Trick::Say("{tag} NO [BADCHARSET (US-ASCII)] not such letters\r\n".to_owned()),
    );
    let search = bench.search("hello");
    bench.send(SearchCommand::SearchServer { search });
    let done = bench.results(is_done).await;
    assert_eq!(cut(&done), Some(vec![bench.accounts[1]]));
}

/// What can still be had is said only where there is no row to scroll to.
#[tokio::test]
async fn that_there_is_more_is_said_where_nothing_is_shown() {
    let (mut bench, _) = Bench::new(1).await;
    let fake = imap_server::Fake::with_mails(imap_server::EVERYTHING, 60);
    bench.put_at(0, &fake).await;
    fake.trick("UID SEARCH", Trick::Late(Duration::from_millis(200)));
    let search = bench.search("hello category:none");
    bench.send(SearchCommand::SearchServer { search });
    let done = bench.results(is_done).await;
    // It was looked through to its end, though nothing in it was a result.
    assert_eq!((done.on_server, cut(&done)), (0, Some(Vec::new())));
}

/// Of several folders the rest can begin as early as the newest that any of them still has.
#[tokio::test]
async fn the_rest_of_several_folders_begins_with_the_newest() {
    let (mut bench, _) = Bench::new(1).await;
    add_folder(&bench.store, bench.accounts[0], "Archive").await;
    let fake = imap_server::Fake::with_mails(imap_server::EVERYTHING, 210);
    fake.folder("Archive", |folder| {
        for number in 1_001..=1_210 {
            folder.add(&imap_server::mail(number));
        }
    });
    for (inbox, archive) in [(5, 2), (2, 5)] {
        fake.inbox(|folder| {
            for mail in &mut folder.mails {
                mail.received = format!("0{inbox}-Mar-2026 10:00:00 +0000");
            }
        });
        fake.folder("Archive", |folder| {
            for mail in &mut folder.mails {
                mail.received = format!("0{archive}-Mar-2026 10:00:00 +0000");
            }
        });
        bench.put_at(0, &fake).await;
        let now = "2026-12-22T09:00[UTC]".parse().unwrap();
        let plan = Plan::new(
            &bench.store,
            Query::parse("hello in:inbox in:archive"),
            my_mail_search::Calendar::at(&now, Weekday::Monday),
            Box::new(|_, _| true),
        );
        let plan = plan.await.unwrap().unwrap();
        let answer = plan.ask(
            bench.clients.clone(),
            bench.accounts[0],
            bench.tokens[0].clone(),
            None,
            PATIENCE,
        );
        let answer = answer.await.unwrap();
        assert_eq!(answer.hits.len(), 400);
        let reached = answer.rest.unwrap().reached.unwrap();
        let newest: jiff::Timestamp = "2026-03-05T10:00:00Z".parse().unwrap();
        assert_eq!(reached.unix_millis(), newest.as_millisecond());
    }
}

/// One that never answers is given up, and what the others found is shown meanwhile.
#[tokio::test]
async fn a_silent_server_does_not_hold_up_the_others() {
    let (mut bench, _) = Bench::patient(2, Duration::from_secs(2)).await;
    let fake = imap_server::Fake::with_mails(imap_server::EVERYTHING, 3);
    fake.trick("UID SEARCH", Trick::Silence);
    bench.put_at(1, &fake).await;
    bench
        .fake
        .finds("/messages", &[found("old", "Inbox", -900, "hello")]);
    let search = bench.search("hello");
    bench.send(SearchCommand::SearchServer { search });
    let meanwhile = bench.results(|now| now.on_server == 1).await;
    assert_eq!(
        meanwhile.server,
        ServerSearch::Searching {
            accounts: vec![bench.accounts[1]],
        }
    );
    let done = bench.results(is_done).await;
    let ServerSearch::Done { failed, .. } = &done.server else {
        unreachable!()
    };
    assert_eq!(failed.len(), 1);
    assert_eq!(
        (failed[0].0, failed[0].1.reason),
        (bench.accounts[1], ProblemReason::Busy)
    );
    assert_eq!(done.on_server, 1);
    bench.send(SearchCommand::SearchServer { search });
    bench
        .results(|now| is_done(now) && now.on_server == 4)
        .await;
    assert_eq!(bench.fake.asked().len(), 1);
}

/// Microsoft's search does not know what is unread, a mail server does: the one is asked, and of the other it is said.
#[tokio::test]
async fn only_servers_that_know_a_filter_are_asked() {
    let (mut bench, _) = Bench::new(2).await;
    let fake = imap_server::Fake::with_mails(imap_server::EVERYTHING, 3);
    fake.inbox(|inbox| inbox.flag(2, "\\Seen", true));
    let search = bench.search("is:unread");
    let alone = bench.results(|_| true).await;
    assert_eq!(alone.server, ServerSearch::Unavailable);
    bench.put_at(1, &fake).await;
    let search_again = bench.search("is:unread");
    assert_ne!(search, search_again);
    bench
        .results(|now| now.search == search_again && now.server == ServerSearch::Ready)
        .await;
    bench.send(SearchCommand::SearchServer {
        search: search_again,
    });
    let done = bench.results(is_done).await;
    assert_eq!(done.on_server, 2);
    assert_eq!(
        done.server,
        ServerSearch::Done {
            asked: vec![bench.accounts[1]],
            cut: Vec::new(),
            failed: Vec::new(),
            left_out: vec![bench.accounts[0]],
        }
    );
    assert_eq!(bench.fake.asked(), [] as [String; 0]);
}

/// With a filter no server knows, parts without a result are passed over; it ends, and says whether it is the end.
#[tokio::test]
async fn parts_without_a_result_are_passed_over() {
    let (mut bench, _) = Bench::new(1).await;
    let fake = imap_server::Fake::with_mails(imap_server::EVERYTHING, 700);
    fake.inbox(|inbox| inbox.flag(3, "Trip", true));
    bench.put_at(0, &fake).await;
    let search = bench.search("hello category:trip");
    bench.send(SearchCommand::SearchServer { search });
    let done = bench.results(is_done).await;
    assert_eq!(done.on_server, 1);
    assert_eq!(cut(&done), Some(Vec::new()));
    let search = bench.search("hello category:none");
    bench.send(SearchCommand::SearchServer { search });
    let done = bench.results(is_done).await;
    assert_eq!((done.search, done.on_server), (search, 0));
    assert_eq!(cut(&done), Some(Vec::new()));
}

/// What a mail server found is stored when it is opened, and is one of this computer's then.
#[tokio::test]
async fn a_result_of_a_mail_server_is_stored_and_opened() {
    let (mut bench, _) = Bench::new(1).await;
    let fake = imap_server::Fake::with_mails(imap_server::EVERYTHING, 3);
    bench.put_at(0, &fake).await;
    // A search that is given up does not answer in the place of the next.
    fake.trick("UID SEARCH", Trick::Late(Duration::from_millis(300)));
    let first = bench.search("hello");
    bench.send(SearchCommand::SearchServer { search: first });
    bench
        .results(|now| matches!(now.server, ServerSearch::Searching { .. }))
        .await;
    let search = bench.search("subject:2");
    bench.send(SearchCommand::SearchServer { search });
    let done = bench.results(is_done).await;
    assert_eq!((done.search, done.on_server), (search, 1));
    let rows = bench.rows(search).await;
    let ResultRow::OnServer(row) = &rows[0] else {
        panic!("{rows:?}");
    };
    assert_eq!(
        row.folder,
        Some((FolderName::new("Inbox"), FolderRole::Inbox))
    );
    bench.send(SearchCommand::Open {
        search,
        result: rows[0].key(),
    });
    let message = loop {
        match bench.next().await {
            SearchEvent::Opened { message, .. } => break message,
            SearchEvent::OpenFailed { problem, .. } => panic!("{problem:?}"),
            _ => {}
        }
    };
    let stored = bench.store.message(message).await.unwrap().unwrap();
    assert_eq!(stored.subject.as_str(), "Number 2");
    let results = bench.results(|now| now.here == 1).await;
    assert_eq!(results.on_server, 0);
}

#[tokio::test]
async fn offline_nobody_is_asked() {
    let (mut bench, inboxes) = Bench::new(1).await;
    bench.write(inboxes[0], vec![mail("a", 0, "Budget")]).await;
    bench.network.send_replace(Connectivity::Offline);
    let search = bench.search("budget");
    let results = bench.results(|_| true).await;
    assert_eq!(results.here, 1);
    assert_eq!(results.server, ServerSearch::Offline);
    bench.send(SearchCommand::SearchServer { search });
    assert_eq!(
        bench.told_in(Duration::from_millis(100)).await,
        [] as [&str; 0]
    );
    bench.network.send_replace(Connectivity::Online);
    let results = bench.results(|_| true).await;
    // Not by itself: the button is back.
    assert_eq!(results.server, ServerSearch::Ready);
    assert_eq!(bench.fake.asked(), [] as [String; 0]);
}

#[tokio::test]
async fn a_result_of_the_server_is_stored_and_opened() {
    let (mut bench, _) = Bench::new(1).await;
    let old = found("old", "Inbox", -900, "budget");
    let hidden = found("lost", "Nowhere", -901, "budget");
    let gone = found("gone", "Inbox", -902, "budget");
    bench
        .fake
        .finds("/messages", &[old.clone(), hidden.clone(), gone]);
    bench.fake.serve(
        "/messages/old",
        ResponseTemplate::new(200).set_body_json(&old),
    );
    bench.fake.serve(
        "/messages/lost",
        ResponseTemplate::new(200).set_body_json(&hidden),
    );
    let search = bench.search("budget");
    bench.send(SearchCommand::SearchServer { search });
    assert_eq!(bench.results(is_done).await.on_server, 3);
    let account = bench.accounts[0];
    let key = |id: &str| ResultKey::OnServer {
        account,
        id: id.parse().unwrap(),
    };
    for id in ["gone", "lost"] {
        bench.send(SearchCommand::Open {
            search,
            result: key(id),
        });
        loop {
            if let SearchEvent::OpenFailed {
                result, problem, ..
            } = bench.next().await
            {
                assert_eq!(result, key(id));
                assert_eq!(problem.reason, ProblemReason::NotFound);
                break;
            }
        }
    }
    bench.send(SearchCommand::Open {
        search,
        result: key("old"),
    });
    let message = loop {
        if let SearchEvent::Opened { message, .. } = bench.next().await {
            break message;
        }
    };
    let stored = bench.store.message(message).await.unwrap().unwrap();
    assert_eq!(stored.subject.as_str(), "budget");
    // It is one of this computer's now.
    let results = bench.results(|results| results.here == 1).await;
    assert_eq!(results.on_server, 2);
    // Asked for by its old name, it is there at once.
    let asked = bench.fake.asked().len();
    bench.send(SearchCommand::Open {
        search,
        result: key("old"),
    });
    loop {
        if let SearchEvent::Opened { message: again, .. } = bench.next().await {
            assert_eq!(again, message);
            break;
        }
    }
    assert_eq!(bench.fake.asked().len(), asked);
}

#[tokio::test]
async fn an_account_that_goes_takes_its_results_with_it() {
    let (mut bench, _) = Bench::new(2).await;
    bench
        .fake
        .finds("/messages", &[found("old", "Inbox", -900, "budget")]);
    let search = bench.search("budget");
    bench.send(SearchCommand::SearchServer { search });
    assert_eq!(bench.results(is_done).await.on_server, 2);
    bench.mailboxes.send_modify(|boxes| {
        boxes.remove(1);
    });
    assert_eq!(bench.results(|_| true).await.on_server, 1);
    // What is left of it cannot be opened.
    bench.send(SearchCommand::Open {
        search,
        result: ResultKey::OnServer {
            account: bench.accounts[1],
            id: "old".parse().unwrap(),
        },
    });
    loop {
        if let SearchEvent::OpenFailed { problem, .. } = bench.next().await {
            assert_eq!(problem.reason, ProblemReason::SignInAgain);
            break;
        }
    }
}

#[tokio::test]
async fn recent_searches_are_those_that_led_somewhere() {
    let (mut bench, inboxes) = Bench::new(1).await;
    let ids = bench.write(inboxes[0], vec![mail("a", 0, "Budget")]).await;
    let search = bench.search("bugdet");
    bench.results(|results| results.search == search).await;
    bench.send(SearchCommand::Close { search });
    let search = bench.search("budget");
    bench.results(|results| results.search == search).await;
    bench.send(SearchCommand::Open {
        search,
        result: ResultKey::Stored(ids[0]),
    });
    assert_eq!(bench.recents().await, ["budget"]);
    let search = bench.search("nadia");
    bench.results(|results| results.search == search).await;
    bench.send(SearchCommand::Close { search });
    assert_eq!(bench.recents().await, ["nadia", "budget"]);
    bench.send(SearchCommand::QueryRecents);
    assert_eq!(bench.recents().await, ["nadia", "budget"]);
    bench.send(SearchCommand::ForgetRecent("budget".to_owned()));
    assert_eq!(bench.recents().await, ["nadia"]);
    bench.send(SearchCommand::ClearRecents);
    assert_eq!(bench.recents().await, [] as [String; 0]);
}

#[tokio::test]
async fn choices_leave_their_own_filter_out() {
    let (mut bench, inboxes) = Bench::new(1).await;
    let old = add_folder(&bench.store, bench.accounts[0], "Old").await;
    let mut from_omar = mail("b", 1, "Budget");
    from_omar.from = Some(person("Omar"));
    bench.write(inboxes[0], vec![mail("a", 0, "Budget")]).await;
    bench
        .write(old, vec![from_omar, mail("c", 2, "Budget")])
        .await;
    let search = bench.search("budget from:nadia in:old");
    bench.results(|results| results.here == 1).await;
    for of in [ChoicesOf::From, ChoicesOf::Folder] {
        bench.send(SearchCommand::RequestChoices { search, of });
        let choices = loop {
            if let SearchEvent::Choices { choices, .. } = bench.next().await {
                break choices;
            }
        };
        match choices {
            Choices::From(people) => {
                assert_eq!(of, ChoicesOf::From);
                let mut names: Vec<_> = people.iter().map(|p| p.mailbox.name.as_str()).collect();
                names.sort_unstable();
                assert_eq!(names, ["Nadia", "Omar"]);
            }
            Choices::Folder(folders) => {
                assert_eq!(of, ChoicesOf::Folder);
                assert_eq!(folders.len(), 2);
            }
        }
    }
}

#[tokio::test]
async fn a_database_that_breaks_is_told() {
    let (mut bench, inboxes) = Bench::new(1).await;
    bench.write(inboxes[0], vec![mail("a", 0, "Budget")]).await;
    rusqlite::Connection::open(bench.directory.path().join("mail.db"))
        .unwrap()
        .execute_batch("ALTER TABLE search_documents RENAME TO away;")
        .unwrap();
    let search = bench.search("budget");
    loop {
        if let SearchEvent::Failed {
            search: failed,
            problem,
        } = bench.next().await
        {
            assert_eq!(failed, search);
            assert_eq!(problem.reason, ProblemReason::Storage);
            break;
        }
    }
}

#[tokio::test]
async fn the_shutdown_keeps_the_last_search_and_lets_the_store_close() {
    let (mut bench, inboxes) = Bench::new(1).await;
    bench.write(inboxes[0], vec![mail("a", 0, "Budget")]).await;
    let search = bench.search("budget");
    bench.results(|results| results.here == 1).await;
    bench.send(SearchCommand::Close { search });
    let (reply, stopped) = oneshot::channel();
    bench.inputs.send(Input::Shutdown(reply)).unwrap();
    tokio::time::timeout(PATIENCE, stopped)
        .await
        .unwrap()
        .unwrap();
    bench.hub.await.unwrap();
    assert_eq!(
        bench
            .store
            .recent_searches(my_mail_store::Searched::Mail)
            .await
            .unwrap(),
        ["budget"]
    );
    bench.store.close().await.unwrap();
}

#[test]
fn without_mail_everything_has_an_answer() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let events = EventSink::new(tx);
    let search = SearchId(1);
    let result = ResultKey::Stored(MessageId::from_raw(1).unwrap());
    let request = SearchRequest {
        id: search,
        text: "budget".to_owned(),
        order: SearchOrder::Newest,
        date_order: DateOrder::DayFirst,
        week_start: Weekday::Monday,
    };
    for (command, answer) in [
        (SearchCommand::Search(request), Some("Search::Results")),
        (
            SearchCommand::RequestRows {
                search,
                first: 0,
                count: 1,
            },
            Some("Search::Rows"),
        ),
        (
            SearchCommand::Open { search, result },
            Some("Search::OpenFailed"),
        ),
        (
            SearchCommand::RequestChoices {
                search,
                of: ChoicesOf::From,
            },
            Some("Search::Choices"),
        ),
        (
            SearchCommand::RequestChoices {
                search,
                of: ChoicesOf::Folder,
            },
            Some("Search::Choices"),
        ),
        (SearchCommand::QueryRecents, Some("Search::Recents")),
        (SearchCommand::ClearRecents, Some("Search::Recents")),
        (
            SearchCommand::ForgetRecent("budget".to_owned()),
            Some("Search::Recents"),
        ),
        (SearchCommand::SearchServer { search }, None),
        (SearchCommand::Close { search }, None),
    ] {
        assert!(!format!("{command:?}").contains("budget"));
        answer_without_mail(&command, &events);
        assert_eq!(rx.try_recv().ok().map(|event| event.kind()), answer);
    }
}

// ----- "Find encrypted mail by its text" -----

impl Bench {
    async fn inside(&mut self) -> InsideEncrypted {
        loop {
            if let SearchEvent::InsideEncrypted(state) = self.next().await {
                return state;
            }
        }
    }

    fn sql(&self, sql: &str) {
        let database = rusqlite::Connection::open(self.directory.path().join("mail.db")).unwrap();
        database.busy_timeout(PATIENCE).unwrap();
        database.execute_batch(sql).unwrap();
    }
}

#[tokio::test]
async fn whether_encrypted_mail_is_found_by_its_text_is_told_and_switched() {
    let (mut bench, _) = Bench::new(1).await;
    bench.send(SearchCommand::QueryInsideEncrypted);
    assert_eq!(bench.inside().await, InsideEncrypted::Off);
    bench.send(SearchCommand::FindInsideEncrypted(true));
    assert_eq!(bench.inside().await, InsideEncrypted::On);
    bench.send(SearchCommand::QueryInsideEncrypted);
    assert_eq!(bench.inside().await, InsideEncrypted::On);
    bench.send(SearchCommand::FindInsideEncrypted(false));
    assert_eq!(bench.inside().await, InsideEncrypted::Leaving);
    assert_eq!(bench.inside().await, InsideEncrypted::Off);
}

#[tokio::test]
async fn that_it_could_not_be_switched_is_told() {
    let (mut bench, _) = Bench::new(1).await;
    bench.sql(
        "CREATE TRIGGER held BEFORE INSERT ON opened_text_rule BEGIN SELECT RAISE(ABORT, 'held'); END",
    );
    bench.send(SearchCommand::FindInsideEncrypted(true));
    assert_eq!(bench.inside().await, InsideEncrypted::NotOn);
    bench.sql("DROP TRIGGER held");
    bench.send(SearchCommand::FindInsideEncrypted(true));
    assert_eq!(bench.inside().await, InsideEncrypted::On);

    bench.sql(
        "CREATE TRIGGER held BEFORE UPDATE ON opened_text_rule BEGIN SELECT RAISE(ABORT, 'held'); END",
    );
    bench.send(SearchCommand::FindInsideEncrypted(false));
    assert_eq!(bench.inside().await, InsideEncrypted::Leaving);
    assert_eq!(bench.inside().await, InsideEncrypted::NotLeft);
    bench.sql("DROP TRIGGER held");
    bench.send(SearchCommand::FindInsideEncrypted(false));
    assert_eq!(bench.inside().await, InsideEncrypted::Leaving);
    assert_eq!(bench.inside().await, InsideEncrypted::Off);
}

/// The texts are gone, and the end of it couldn't be written down: whoever looks at the page later can try again.
#[tokio::test]
async fn whoever_asks_after_a_failure_can_try_again() {
    let (mut bench, _) = Bench::new(1).await;
    bench.send(SearchCommand::FindInsideEncrypted(true));
    assert_eq!(bench.inside().await, InsideEncrypted::On);
    bench.sql(
        "CREATE TRIGGER held BEFORE DELETE ON opened_text_rule BEGIN SELECT RAISE(ABORT, 'held'); END",
    );
    bench.send(SearchCommand::FindInsideEncrypted(false));
    assert_eq!(bench.inside().await, InsideEncrypted::Leaving);
    assert_eq!(bench.inside().await, InsideEncrypted::NotLeft);
    bench.send(SearchCommand::QueryInsideEncrypted);
    assert_eq!(bench.inside().await, InsideEncrypted::NotLeft);
    bench.sql("DROP TRIGGER held");
    bench.send(SearchCommand::FindInsideEncrypted(false));
    assert_eq!(bench.inside().await, InsideEncrypted::Leaving);
    assert_eq!(bench.inside().await, InsideEncrypted::Off);
}

#[tokio::test]
async fn what_was_not_deleted_before_my_mail_was_closed_is_at_the_next_start() {
    let (mut bench, _) = Bench::new(1).await;
    bench.hub.abort();
    bench.sql("INSERT INTO opened_text_rule VALUES (1, 'leaving')");
    let (tx, rx) = mpsc::unbounded_channel();
    let opened = open(Parts {
        store: bench.store.clone(),
        clients: bench.clients.clone(),
        mailboxes: bench.mailboxes.subscribe(),
        network: bench.network.subscribe(),
        settings: bench.settings.subscribe(),
        pace: Pace {
            refresh: Duration::from_millis(10),
            patience: PATIENCE,
            indexer: QUICK,
        },
        events: EventSink::new(tx),
    });
    (bench.inputs, bench.events) = (opened.inputs, Events::new(rx));
    bench.hub = tokio::spawn(opened.run);
    assert_eq!(bench.inside().await, InsideEncrypted::Leaving);
    assert_eq!(bench.inside().await, InsideEncrypted::Off);
}
