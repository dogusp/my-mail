//! The hub over a real store, with a fake Microsoft Graph (`wiremock`, on this computer).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use my_mail_auth::AccessToken;
use my_mail_graph::{
    AccessTokens, GraphConfig, GraphEndpoint, RetryPolicy, TokenProblem, TokenUnavailable,
};
use my_mail_model::{
    AccountId, AppRegistration, ClaimedAddress, Classification, DeltaCursor, DisplayName,
    FlagStatus, FolderId, FolderName, FolderRole, IdentityKey, Importance, Mailbox as Person,
    MessageId, NewAccount, ObjectId, Preview, RemoteFolder, RemoteMessage, Subject, Timestamp,
};
use my_mail_search::{DateOrder, Weekday};
use my_mail_store::{FolderChange, FolderPage, MessageChange, MessagePage, SearchOrder};
use serde_json::{Value, json};
use tokio::task::JoinHandle;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate, matchers};

use super::*;
use crate::Events;
use crate::reading::ProblemReason;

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
    let new = NewAccount {
        identity: IdentityKey {
            tenant_id: "11111111-2222-4333-8444-555555555555".parse().unwrap(),
            object_id: ObjectId::from_bytes(bytes).unwrap(),
        },
        address: format!("user{number}@example.com").parse().unwrap(),
        display_name: DisplayName::new(&format!("User {number}")),
        registration: AppRegistration::MyMail,
    };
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

#[derive(Clone, Default)]
struct Tokens {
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
}

// ----- The hub -----

struct Bench {
    fake: Fake,
    _server: MockServer,
    store: Store,
    accounts: Vec<AccountId>,
    tokens: Vec<Tokens>,
    mailboxes: watch::Sender<Mailboxes<Tokens>>,
    network: watch::Sender<Connectivity>,
    _settings: watch::Sender<Settings>,
    inputs: mpsc::UnboundedSender<Input>,
    events: Events,
    hub: JoinHandle<()>,
    last: u64,
    directory: tempfile::TempDir,
}

impl Bench {
    /// With so many accounts, each with an Inbox.
    async fn new(accounts: u8) -> (Self, Vec<FolderId>) {
        let fake = Fake::default();
        let server = MockServer::start().await;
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
        let opened = open(Parts {
            store: store.clone(),
            clients: Clients::new(graph),
            mailboxes: mailboxes.subscribe(),
            network: network.subscribe(),
            settings: settings.subscribe(),
            pace: Pace {
                refresh: Duration::from_millis(10),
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
            mailboxes,
            network,
            _settings: settings,
            inputs: opened.inputs,
            events: Events::new(rx),
            hub: tokio::spawn(opened.run),
            last: 0,
            directory,
        };
        (bench, inboxes)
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

fn is_done(results: &SearchResults) -> bool {
    matches!(results.server, ServerSearch::Done { .. })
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
    assert_eq!(searching.server, ServerSearch::Searching);
    let done = bench.results(is_done).await;
    assert_eq!(
        done.server,
        ServerSearch::Done {
            cut: false,
            failed: Vec::new()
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
            cut: false,
            failed: Vec::new()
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
    assert_eq!(bench.store.recent_searches().await.unwrap(), ["budget"]);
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
