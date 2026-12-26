//! The hub over a real store, with a fake Microsoft, a fake Gmail, and a server that runs no rules.

use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use my_mail_auth::AccessToken;
use my_mail_gmail::fake::{FakeGmail, Fault};
use my_mail_gmail::{GmailConfig, QuotaBudget};
use my_mail_graph::{AccessTokens, GraphConfig, TokenUnavailable};
use my_mail_model::{
    AccountId, AppRegistration, Capabilities, ConfirmedFolders, DavServers, DeltaCursor,
    DisplayName, Encryption, FolderId, FolderName, FolderRole, Identity, MailAccess, MailAction,
    MailServer, MailServers, MessageId, NewAccess, NewAccount, Origin, Permissions, RemoteMessage,
    Rule, RuleAction, RuleFolder, RuleId, RuleLock, RuleTest, Subject, Timestamp,
};
use my_mail_provider::RulesAt;
use my_mail_provider::gmail::AnyTokens;
use my_mail_store::{BodyKind, KeptBody, RuleProblem};
use serde_json::{Value, json};
use tokio::task::JoinHandle;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate, matchers};

use super::*;
use crate::Events;
use crate::mail::At;
use crate::reading::ProblemReason;
use crate::reading::tests::{add_account, add_folder, error, graph, put, remote};
use crate::test_server::own_server;

const PATIENCE: Duration = Duration::from_secs(20);

const PACE: Pace = Pace {
    every: Duration::from_hours(1),
    again: Duration::from_millis(200),
    look: Duration::from_millis(5),
    undo: Duration::from_millis(400),
};

// ----- Microsoft -----

#[derive(Default)]
struct Exchange {
    rules: Vec<Value>,
    made: usize,
    texts: Vec<(String, u16, String)>,
    /// Method, status, code, how often, and whether the change is made all the same.
    fails: Vec<(String, u16, &'static str, usize, bool)>,
    asked: Vec<String>,
    /// The answer to a deletion takes a while.
    slow_deletes: bool,
    /// So does a text.
    slow_texts: bool,
    /// A condition it leaves out of what it is given.
    leaves_out: Option<&'static str>,
    /// Nobody may ask for a folder.
    hides_folders: bool,
}

#[derive(Clone, Default)]
struct Microsoft(Arc<Mutex<Exchange>>);

impl Microsoft {
    fn state(&self) -> std::sync::MutexGuard<'_, Exchange> {
        self.0.lock().unwrap()
    }

    fn fail(&self, method: &str, status: u16, code: &'static str, times: usize, is_made: bool) {
        let fail = (method.to_owned(), status, code, times, is_made);
        self.state().fails.push(fail);
    }

    fn rules(&self) -> Vec<Value> {
        self.state().rules.clone()
    }

    fn put(&self, name: &str, word: &str, actions: &Value) -> String {
        let mut state = self.state();
        state.made += 1;
        let id = format!("r{}", state.made);
        let sequence = state.rules.len() + 1;
        state.rules.push(json!({
            "id": id, "displayName": name, "sequence": sequence, "isEnabled": true, "hasError": false,
            "isReadOnly": false, "conditions": {"subjectContains": [word]}, "actions": actions,
        }));
        id
    }

    fn asked(&self, what: &str) -> usize {
        let state = self.state();
        state.asked.iter().filter(|asked| *asked == what).count()
    }
}

impl Exchange {
    fn change(&mut self, method: &str, id: Option<&str>, body: &Value) -> ResponseTemplate {
        let at = id.and_then(|id| self.rules.iter().position(|rule| rule["id"] == id));
        match (method, at) {
            ("POST", _) => {
                self.made += 1;
                let mut rule = body.clone();
                if let Some(name) = self.leaves_out {
                    rule["conditions"].as_object_mut().unwrap().remove(name);
                }
                rule["id"] = json!(format!("r{}", self.made));
                rule["isReadOnly"] = json!(false);
                rule["hasError"] = json!(false);
                self.rules.push(rule.clone());
                ResponseTemplate::new(201).set_body_json(rule)
            }
            ("PATCH", Some(at)) => {
                for (name, value) in body.as_object().unwrap() {
                    self.rules[at][name] = value.clone();
                }
                ResponseTemplate::new(200).set_body_json(&self.rules[at])
            }
            ("DELETE", Some(at)) => {
                self.rules.remove(at);
                let wait = if self.slow_deletes { 300 } else { 0 };
                ResponseTemplate::new(204).set_delay(Duration::from_millis(wait))
            }
            _ => error(404, "ErrorItemNotFound"),
        }
    }
}

impl Respond for Microsoft {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let path = request
            .url
            .path()
            .trim_start_matches("/v1.0/me/")
            .to_owned();
        let method = request.method.to_string();
        let mut state = self.state();
        let parts: Vec<&str> = path.split('/').collect();
        let body = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        match &parts[..] {
            ["mailFolders", "inbox", "messageRules", rest @ ..] => {
                state.asked.push(method.clone());
                let fail = state
                    .fails
                    .iter_mut()
                    .find(|fail| fail.0 == method && fail.3 > 0);
                let mut answer = None;
                if let Some((_, status, code, times, is_made)) = fail {
                    *times -= 1;
                    answer = Some(error(*status, code));
                    if !*is_made {
                        return error(*status, code);
                    }
                }
                let id = rest.first().copied();
                let done = match (method.as_str(), id) {
                    ("GET", None) => {
                        ResponseTemplate::new(200).set_body_json(json!({"value": state.rules}))
                    }
                    ("GET", Some(id)) => state
                        .rules
                        .iter()
                        .find(|rule| rule["id"] == id)
                        .map_or_else(
                            || error(404, "ErrorItemNotFound"),
                            |rule| ResponseTemplate::new(200).set_body_json(rule),
                        ),
                    (method, id) => state.change(method, id, &body),
                };
                answer.unwrap_or(done)
            }
            ["mailFolders", _] if state.hides_folders => error(403, "ErrorAccessDenied"),
            ["mailFolders", id] => ResponseTemplate::new(200).set_body_json(json!({
                "id": id, "displayName": id, "parentFolderId": "root", "childFolderCount": 0,
                "unreadItemCount": 0, "totalItemCount": 0, "isHidden": false,
            })),
            ["messages", id] => {
                state.asked.push(format!("text {id}"));
                let wait = Duration::from_millis(if state.slow_texts { 500 } else { 0 });
                let text = state.texts.iter().find(|(known, ..)| known == id);
                text.map_or_else(
                    || error(404, "ErrorItemNotFound"),
                    |(_, status, text)| {
                        if *status == 200 {
                            ResponseTemplate::new(200)
                                .set_delay(wait)
                                .set_body_json(crate::reading::tests::html_body(text))
                        } else {
                            error(*status, "ErrorInternalServerError")
                        }
                    },
                )
            }
            _ => error(404, "ErrorItemNotFound"),
        }
    }
}

// ----- The accounts -----

#[derive(Clone)]
enum Server {
    Microsoft,
    Gmail(Box<GmailConfig>, AnyTokens),
    Other,
}

#[derive(Clone)]
struct Tokens(Arc<Server>);

impl AccessTokens for Tokens {
    fn access_token(&self) -> impl Future<Output = Result<AccessToken, TokenUnavailable>> + Send {
        std::future::ready(Ok(AccessToken::new(
            "fake-token".to_owned(),
            SystemTime::now() + Duration::from_secs(3600),
        )))
    }

    fn reject(&self, _: &AccessToken) -> impl Future<Output = ()> + Send {
        std::future::ready(())
    }
}

impl Mailbox for Tokens {
    fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    fn refused(&self, _: Option<String>) {}

    fn at(&self) -> At {
        match &*self.0 {
            Server::Microsoft => At::Microsoft,
            Server::Gmail(config, tokens) => At::Gmail(config.clone(), tokens.clone()),
            Server::Other => At::Unknown,
        }
    }
}

struct Bench {
    microsoft: Microsoft,
    server: MockServer,
    store: Store,
    account: AccountId,
    inbox: FolderId,
    travel: FolderId,
    mailboxes: watch::Sender<Mailboxes<Tokens>>,
    network: watch::Sender<Connectivity>,
    mail: mpsc::UnboundedReceiver<mail::Input>,
    inputs: mpsc::UnboundedSender<Input>,
    events: Events,
    hub: JoinHandle<()>,
    page: Option<RulesPage>,
    dir: tempfile::TempDir,
}

type Running = (
    mpsc::UnboundedSender<Input>,
    Events,
    JoinHandle<()>,
    mpsc::UnboundedReceiver<mail::Input>,
);

fn start(
    store: &Store,
    graph: GraphConfig,
    mailboxes: &watch::Sender<Mailboxes<Tokens>>,
    network: &watch::Sender<Connectivity>,
) -> Running {
    let (events, heard) = mpsc::unbounded_channel();
    let (mail, told) = mpsc::unbounded_channel();
    let opened = open(Parts {
        store: store.clone(),
        clients: Clients::new(graph, store.clone()),
        mailboxes: mailboxes.subscribe(),
        network: network.subscribe(),
        mail: Some(mail),
        pace: PACE,
        events: EventSink::new(events),
    });
    (
        opened.inputs,
        Events::new(heard),
        tokio::spawn(opened.run),
        told,
    )
}

fn has(word: &str) -> RuleTest {
    RuleTest::SubjectHas(vec![word.to_owned()])
}

impl Bench {
    async fn new(server: Server) -> Self {
        Self::with(server, "travel").await
    }

    async fn with(server_kind: Server, travel: &str) -> Self {
        let microsoft = Microsoft::default();
        let server = own_server().await;
        Mock::given(matchers::any())
            .respond_with(microsoft.clone())
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("data")).await.unwrap();
        let account = match &server_kind {
            Server::Microsoft => add_account(&store, 1).await,
            Server::Gmail(..) => add_other(&store, NewAccess::Gmail).await,
            Server::Other => add_other(&store, mail_servers()).await,
        };
        let inbox = add_folder(&store, account, "inbox", FolderRole::Inbox).await;
        let travel = add_folder(&store, account, travel, FolderRole::Regular).await;
        let mailboxes = watch::Sender::new(vec![(account, Tokens(Arc::new(server_kind)))]);
        let network = watch::Sender::new(Connectivity::Online);
        let (inputs, events, hub, mail) = start(&store, graph(&server), &mailboxes, &network);
        Self {
            microsoft,
            server,
            store,
            account,
            inbox,
            travel,
            mailboxes,
            network,
            mail,
            inputs,
            events,
            hub,
            page: None,
            dir,
        }
    }

    /// At Microsoft, with its warning read.
    async fn at_microsoft() -> Self {
        let bench = Self::new(Server::Microsoft).await;
        bench.store.rule_warning_seen(bench.account).await.unwrap();
        bench
    }

    async fn stop(&mut self) {
        let (reply, done) = oneshot::channel();
        self.inputs.send(Input::Shutdown(reply)).unwrap();
        done.await.unwrap();
        (&mut self.hub).await.unwrap();
    }

    fn start(&mut self) {
        (self.inputs, self.events, self.hub, self.mail) = start(
            &self.store,
            graph(&self.server),
            &self.mailboxes,
            &self.network,
        );
        self.page = None;
    }

    fn send(&self, command: RulesCommand) {
        self.inputs.send(Input::Command(command)).unwrap();
    }

    fn open(&self) {
        let account = self.account;
        self.send(RulesCommand::Open { account });
    }

    async fn next(&mut self) -> RulesEvent {
        let event = tokio::time::timeout(PATIENCE, self.events.recv()).await;
        let Ok(event) = event else {
            panic!("nothing was said; the last page was {:?}", self.page);
        };
        let Event::Rules(event) = event.unwrap() else {
            panic!("another hub's event");
        };
        if let RulesEvent::Page(page) = &event {
            self.page = Some((**page).clone());
        }
        event
    }

    /// The next event that is no page and no progress.
    async fn answer(&mut self) -> RulesEvent {
        loop {
            match self.next().await {
                RulesEvent::Page(_) | RulesEvent::Running { .. } => {}
                event => return event,
            }
        }
    }

    /// Waits for a page like this.
    async fn page(&mut self, is_it: impl Fn(&RulesPage) -> bool) -> RulesPage {
        loop {
            if let Some(page) = self.page.as_ref().filter(|page| is_it(page)) {
                return page.clone();
            }
            self.next().await;
        }
    }

    /// The page once everything was sent and read.
    async fn settled(&mut self) -> RulesPage {
        self.page(|page| {
            page.state == RulesState::Ready && page.rules.iter().all(|rule| !rule.is_waiting)
        })
        .await
    }

    fn folder(&self) -> RuleFolder {
        RuleFolder {
            id: Some(self.travel),
            server: None,
            name: FolderName::new("Travel"),
        }
    }

    fn rule(&self, name: &str, test: RuleTest) -> Rule<RuleFolder> {
        Rule {
            name: name.to_owned(),
            tests: vec![test],
            one_is_enough: false,
            exceptions: Vec::new(),
            actions: vec![RuleAction::MoveTo(self.folder())],
            stops: false,
        }
    }

    /// The rule as it is shown now, to be changed.
    async fn seen(&self, id: RuleId) -> Option<(RuleId, i64)> {
        let rule = self.store.rule(id).await.unwrap().unwrap();
        Some((id, rule.version))
    }

    fn save(&self, id: Option<(RuleId, i64)>, rule: Rule<RuleFolder>, also_inbox: bool) {
        self.send(RulesCommand::Save {
            account: self.account,
            id,
            rule,
            also_inbox,
        });
    }

    async fn saved(&mut self, rule: Rule<RuleFolder>) -> RuleId {
        self.save(None, rule, false);
        match self.answer().await {
            RulesEvent::Saved {
                id, is_new: true, ..
            } => id,
            other => panic!("{other:?}"),
        }
    }

    async fn arrives(&self, id: &str, subject: &str) -> MessageId {
        let message = RemoteMessage {
            subject: Subject::new(subject),
            ..remote(id, Timestamp::now().unix_millis())
        };
        put(&self.store, self.inbox, message).await
    }

    async fn folder_of(&self, id: MessageId) -> FolderId {
        self.store.message(id).await.unwrap().unwrap().folder
    }

    /// Waits until the hub told the hub of mail that these moved.
    async fn moved(&mut self, ids: &[MessageId]) {
        let mut left: Vec<MessageId> = ids.to_vec();
        while !left.is_empty() {
            let told = tokio::time::timeout(PATIENCE, self.mail.recv()).await;
            let Some(mail::Input::Touched(touched)) = told.expect("no message moved") else {
                panic!("something else was said");
            };
            left.retain(|id| !touched.messages.contains(id));
        }
        for id in ids {
            assert_eq!(self.folder_of(*id).await, self.travel);
        }
    }

    /// What is wrong with each rule, as it is written down.
    async fn problems(&self) -> Vec<Option<RuleProblem>> {
        let rules = self.store.rules(self.account).await.unwrap();
        rules.iter().map(|rule| rule.problem).collect()
    }

    /// Does this to the database, beside my-mail.
    fn execute(&self, sql: &str) {
        let file = self.dir.path().join("data").join("mail.db");
        let database = rusqlite::Connection::open(file).unwrap();
        database.busy_timeout(PATIENCE).unwrap();
        database.execute_batch(sql).unwrap();
    }

    /// Nothing waits for a rule any more.
    async fn all_sorted(&self) {
        let look = async {
            loop {
                let (mails, later) = self
                    .store
                    .rule_mail(self.account, 10, Timestamp::now())
                    .await
                    .unwrap();
                if mails.is_empty() && later.is_none() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(PATIENCE, look)
            .await
            .expect("mail still waits");
    }
}

// ----- At Microsoft -----

#[tokio::test]
async fn a_rule_is_made_changed_and_deleted_at_microsoft() {
    let mut bench = Bench::at_microsoft().await;
    bench
        .microsoft
        .put("Boss", "report", &json!({"markAsRead": true}));
    bench.open();
    let page = bench.settled().await;
    assert_eq!(page.server, Some(RulesAt::Microsoft));
    assert_eq!(
        page.rules[0].sentence,
        "Subject has “report” · mark as read"
    );
    let id = bench.saved(bench.rule("", has("booking"))).await;
    let page = bench
        .page(|page| page.rules.len() == 2 && !page.rules[1].is_waiting)
        .await;
    let row = &page.rules[1];
    // Without a name it is called by what it does.
    assert_eq!(
        row.name,
        "Subject has “booking” · move to travel".replace("travel", "Travel")
    );
    assert!(row.id == id && row.runs == RuleHome::Microsoft && row.is_on && row.can_run_now);
    let made = &bench.microsoft.rules()[1];
    assert_eq!(made["actions"]["moveToFolder"], "travel");
    assert_eq!(made["sequence"], 2);

    let seen = bench.seen(id).await;
    bench.save(seen, bench.rule("Trips", has("ticket")), false);
    assert!(matches!(
        bench.answer().await,
        RulesEvent::Saved { is_new: false, .. }
    ));
    bench
        .page(|page| page.rules[1].name == "Trips" && !page.rules[1].is_waiting)
        .await;
    assert_eq!(bench.microsoft.rules()[1]["displayName"], "Trips");
    bench.send(RulesCommand::Switch { id, is_on: false });
    bench
        .page(|page| !page.rules[1].is_on && !page.rules[1].is_waiting)
        .await;
    assert_eq!(bench.microsoft.rules()[1]["isEnabled"], false);
    bench.send(RulesCommand::Move { id, to: 0 });
    bench.page(|page| page.rules[0].id == id).await;
    let look = async {
        while bench.microsoft.rules()[1]["sequence"].as_i64()
            >= bench.microsoft.rules()[0]["sequence"].as_i64()
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, look)
        .await
        .expect("the order was not sent");

    // Deleted and brought back: Microsoft heard nothing of it.
    bench.send(RulesCommand::Delete { id });
    assert_eq!(
        bench.answer().await,
        RulesEvent::Deleted {
            id,
            name: "Trips".to_owned()
        }
    );
    bench.page(|page| page.rules.len() == 1).await;
    bench.send(RulesCommand::UndoDelete { id });
    bench.page(|page| page.rules.len() == 2).await;
    assert_eq!(bench.microsoft.asked("DELETE"), 0);
    bench.send(RulesCommand::Delete { id });
    let gone = async {
        while bench.microsoft.rules().len() > 1 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, gone)
        .await
        .expect("it was not deleted");
    bench.page(|page| page.rules.len() == 1).await;
    // Microsoft's answer has to be here: before it Undo would make the rule anew.
    let left = async {
        let account = bench.account;
        while bench
            .store
            .rule_deletion_due(account)
            .await
            .unwrap()
            .is_some()
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, left)
        .await
        .expect("it is still kept");
    bench.send(RulesCommand::UndoDelete { id });
    loop {
        if bench.answer().await == RulesEvent::Gone {
            break;
        }
    }
}

/// The server deletes it, and Undo is pressed before its answer is here.
#[tokio::test]
async fn undo_during_the_deletion_makes_the_rule_anew() {
    let mut bench = Bench::at_microsoft().await;
    bench
        .microsoft
        .put("Trips", "x", &json!({"markAsRead": true}));
    bench.open();
    let id = bench.settled().await.rules[0].id;
    bench.microsoft.state().slow_deletes = true;
    bench.send(RulesCommand::Delete { id });
    let asked = async {
        while bench.microsoft.asked("DELETE") == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, asked)
        .await
        .expect("it was not deleted");
    bench.send(RulesCommand::UndoDelete { id });
    let made = async {
        while bench.microsoft.asked("POST") == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, made)
        .await
        .expect("it was not made again");
    let page = bench
        .page(|page| page.rules.len() == 1 && !page.rules[0].is_waiting)
        .await;
    assert_eq!(
        (page.rules[0].id, page.rules[0].name.as_str()),
        (id, "Trips")
    );
    assert_eq!(bench.microsoft.rules().len(), 1);
}

#[tokio::test]
async fn an_answer_that_is_lost_makes_no_second_rule() {
    let mut bench = Bench::at_microsoft().await;
    bench
        .microsoft
        .put("Twin", "booking", &json!({"moveToFolder": "travel"}));
    bench.open();
    bench.settled().await;
    // It is made, and nobody hears of it; then my-mail is closed.
    bench
        .microsoft
        .fail("POST", 503, "ErrorServerBusy", 9, true);
    bench.saved(bench.rule("Twin", has("booking"))).await;
    while bench.microsoft.asked("POST") == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    bench.stop().await;
    bench.microsoft.state().fails.clear();
    let made = bench.microsoft.rules().len();
    bench.start();
    bench.open();
    let page = bench
        .page(|page| page.rules.len() >= 2 && page.rules.iter().all(|rule| !rule.is_waiting))
        .await;
    assert_eq!(page.rules.len(), made);
    assert_eq!(bench.microsoft.rules().len(), made, "another was made");
}

#[tokio::test]
async fn nothing_changes_before_the_warning_was_read() {
    let mut bench = Bench::new(Server::Microsoft).await;
    let account = bench.account;
    let there = bench
        .microsoft
        .put("Boss", "x", &json!({"markAsRead": true}));
    bench.open();
    let id = bench.settled().await.rules[0].id;
    for command in [
        RulesCommand::Switch { id, is_on: false },
        RulesCommand::Delete { id },
        RulesCommand::Move { id, to: 0 },
        RulesCommand::Save {
            account,
            id: None,
            rule: bench.rule("New", has("x")),
            also_inbox: false,
        },
    ] {
        bench.send(command);
        assert_eq!(bench.answer().await, RulesEvent::Warn { account });
    }
    // A rule that runs here changes nothing there.
    let here = bench.rule("Here", has("x"));
    let here = Rule {
        actions: vec![RuleAction::Flag],
        ..here
    };
    bench.saved(here).await;
    assert_eq!(bench.microsoft.rules()[0]["id"], there.as_str());
    assert_eq!(
        bench.microsoft.asked("PATCH") + bench.microsoft.asked("POST"),
        0
    );
    bench.send(RulesCommand::ConfirmWarning { account });
    bench.send(RulesCommand::Switch { id, is_on: false });
    bench
        .page(|page| !page.rules[0].is_on && !page.rules[0].is_waiting)
        .await;
}

#[tokio::test]
async fn a_company_that_forbids_it_gets_its_rules_shown() {
    let mut bench = Bench::at_microsoft().await;
    bench
        .microsoft
        .put("Boss", "x", &json!({"markAsRead": true}));
    bench.open();
    let id = bench.settled().await.rules[0].id;
    bench
        .microsoft
        .fail("PATCH", 403, "ErrorAccessDenied", 1, false);
    bench.send(RulesCommand::Switch { id, is_on: false });
    let account = bench.account;
    assert_eq!(bench.answer().await, RulesEvent::Forbidden { account });
    let page = bench
        .page(|page| page.is_forbidden && page.rules[0].is_on)
        .await;
    assert!(!page.rules[0].is_waiting);
    // It is not even tried again.
    bench.save(None, bench.rule("New", has("x")), false);
    assert_eq!(bench.answer().await, RulesEvent::Forbidden { account });
    assert_eq!(bench.microsoft.asked("POST"), 0);
}

#[tokio::test]
async fn what_microsoft_refuses_stays_with_its_reason() {
    let mut bench = Bench::at_microsoft().await;
    bench
        .microsoft
        .fail("POST", 400, "ErrorInvalidRequest", 1, false);
    let id = bench.saved(bench.rule("Travel", has("booking"))).await;
    bench.open();
    let page = bench
        .page(|page| {
            page.rules
                .first()
                .is_some_and(|rule| rule.problem.is_some())
        })
        .await;
    assert_eq!(page.rules[0].problem, Some(RuleProblem::Refused));
    bench.page(|page| page.state == RulesState::Ready).await;
    bench.send(RulesCommand::TryAgain { id });
    let page = bench.settled().await;
    assert_eq!(
        (page.rules[0].problem, bench.microsoft.rules().len()),
        (None, 1)
    );
    // The page itself could not be read: what is known stays on it.
    bench.microsoft.fail("GET", 400, "ErrorInternal", 1, false);
    bench.send(RulesCommand::Reload {
        account: bench.account,
    });
    let page = bench
        .page(|page| matches!(page.state, RulesState::Unavailable(_)))
        .await;
    assert_eq!(page.rules.len(), 1);
    // And is asked for again by itself.
    bench.settled().await;
}

/// A server that has no time says nothing about the rule: it waits, and is sent by itself.
#[tokio::test]
async fn a_busy_server_refuses_nothing() {
    let mut bench = Bench::at_microsoft().await;
    bench
        .microsoft
        .fail("POST", 503, "ErrorServerBusy", 200, false);
    bench.saved(bench.rule("Travel", has("booking"))).await;
    bench.open();
    let page = bench
        .page(|page| page.rules.len() == 1 && matches!(page.state, RulesState::Unavailable(_)))
        .await;
    let row = &page.rules[0];
    assert!(row.is_waiting && row.is_on && row.problem.is_none());
    bench.microsoft.state().fails.clear();
    bench.settled().await;
    assert_eq!(bench.microsoft.rules().len(), 1);
}

#[tokio::test]
async fn without_a_connection_a_rule_waits() {
    let mut bench = Bench::at_microsoft().await;
    bench.network.send_replace(Connectivity::Offline);
    bench.open();
    bench.page(|page| page.is_offline).await;
    bench.saved(bench.rule("Travel", has("booking"))).await;
    let page = bench.page(|page| page.rules.len() == 1).await;
    assert!(page.rules[0].is_waiting && page.state == RulesState::Ready);
    // Closed and opened again meanwhile.
    bench.stop().await;
    bench.start();
    bench.open();
    bench
        .page(|page| page.rules.len() == 1 && page.is_offline)
        .await;
    bench.network.send_replace(Connectivity::Online);
    bench
        .page(|page| !page.is_offline && !page.rules[0].is_waiting)
        .await;
    assert_eq!(bench.microsoft.rules().len(), 1);
}

/// The rule is to run here, or to be deleted, and somebody wrote into it in Outlook since the user saw it.
#[tokio::test]
async fn what_was_changed_in_outlook_meanwhile_is_not_deleted() {
    let words = json!({"conditions": {"subjectContains": ["booking"], "senderContains": ["boss"]}});
    let forwards = json!({"actions": {"moveToFolder": "travel", "forwardTo":
        [{"emailAddress": {"name": "Eve", "address": "eve@example.net"}}]}});
    let off = json!({"isEnabled": false});
    for (change, is_deleted) in [
        (&words, false),
        (&words, true),
        (&forwards, false),
        (&off, false),
    ] {
        let mut bench = Bench::at_microsoft().await;
        bench.open();
        let id = bench.saved(bench.rule("Travel", has("booking"))).await;
        bench
            .page(|page| page.rules.len() == 1 && !page.rules[0].is_waiting)
            .await;
        // Nothing is read between their change and the user's.
        bench.network.send_replace(Connectivity::Offline);
        bench.page(|page| page.is_offline).await;
        let seen = bench.seen(id).await;
        for (name, value) in change.as_object().unwrap() {
            bench.microsoft.state().rules[0][name] = value.clone();
        }
        let theirs = bench.microsoft.rules();
        if is_deleted {
            bench.send(RulesCommand::Delete { id });
        } else {
            // A flag is nothing Microsoft's rules do, so it would run here.
            let mut flags = bench.rule("Travel", has("booking"));
            flags.actions.push(RuleAction::Flag);
            bench.save(seen, flags, false);
        }
        bench.answer().await;
        bench.network.send_replace(Connectivity::Online);
        let page = bench
            .page(|page| {
                page.rules
                    .first()
                    .is_some_and(|rule| rule.problem.is_some())
            })
            .await;
        let row = &page.rules[0];
        assert_eq!(row.problem, Some(RuleProblem::ChangedElsewhere));
        assert_eq!((row.id, row.runs), (id, RuleHome::Microsoft));
        assert_eq!(bench.microsoft.rules(), theirs, "{change}");
        assert_eq!(bench.microsoft.asked("DELETE"), 0);
        assert_eq!(
            row.lock.is_some(),
            std::ptr::eq(change, &raw const forwards)
        );
        assert_eq!(row.is_on, theirs[0]["isEnabled"] == true);
    }
}

/// Something else is sent before Undo is over, and my-mail is closed and opened again: the deletion is sent all the same.
#[tokio::test]
async fn a_deletion_is_not_forgotten() {
    let mut bench = Bench::at_microsoft().await;
    bench.open();
    let one = bench.saved(bench.rule("One", has("one"))).await;
    let two = bench.saved(bench.rule("Two", has("two"))).await;
    bench
        .page(|page| page.rules.len() == 2 && page.rules.iter().all(|rule| !rule.is_waiting))
        .await;
    bench.send(RulesCommand::Delete { id: one });
    bench.send(RulesCommand::Switch {
        id: two,
        is_on: false,
    });
    let left = async |bench: &Bench, count: usize| {
        let look = async {
            while bench.microsoft.rules().len() > count {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(PATIENCE, look)
            .await
            .expect("it was not deleted");
    };
    left(&bench, 1).await;
    bench.send(RulesCommand::Delete { id: two });
    bench.stop().await;
    bench.start();
    left(&bench, 0).await;
}

/// Everything that is written makes the hub look whether something is due, and new mail is written all the time.
#[tokio::test]
async fn a_deletion_that_is_due_waits_for_a_busy_server() {
    let mut bench = Bench::at_microsoft().await;
    let id = bench.saved(bench.rule("Travel", has("booking"))).await;
    bench.open();
    bench.settled().await;
    bench
        .microsoft
        .fail("DELETE", 503, "ErrorServerBusy", 10_000, false);
    bench.send(RulesCommand::Delete { id });
    let asked = async {
        while bench.microsoft.asked("DELETE") == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, asked).await.unwrap();
    let begin = tokio::time::Instant::now();
    for mail in 0..100 {
        bench.arrives(&format!("mail{mail}"), "a").await;
        tokio::time::sleep(PACE.look * 2).await;
    }
    let rounds = begin.elapsed().as_millis() / PACE.again.as_millis() + 2;
    let asked = bench.microsoft.asked("DELETE");
    assert!(
        u128::try_from(asked).unwrap() <= rounds,
        "asked {asked} times in {rounds} waiting times"
    );
    // It is not forgotten either.
    bench.microsoft.state().fails.clear();
    let gone = async {
        while !bench.microsoft.rules().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, gone).await.unwrap();
}

/// The editor was opened, and then the list brought another wording from Outlook.
#[tokio::test]
async fn what_the_editor_did_not_show_is_not_written_over() {
    let mut bench = Bench::at_microsoft().await;
    bench.open();
    let id = bench.saved(bench.rule("Travel", has("booking"))).await;
    bench
        .page(|page| page.rules.len() == 1 && !page.rules[0].is_waiting)
        .await;
    let seen = bench.seen(id).await;
    bench.microsoft.state().rules[0]["conditions"] = json!({"subjectContains": ["theirs"]});
    let account = bench.account;
    bench.send(RulesCommand::Reload { account });
    bench
        .page(|page| page.rules[0].rule.tests == [has("theirs")])
        .await;
    bench.save(seen, bench.rule("Travel", has("mine")), false);
    assert_eq!(
        bench.answer().await,
        RulesEvent::ChangedElsewhere { account, id }
    );
    let page = bench.page(|page| page.rules[0].problem.is_some()).await;
    assert_eq!(page.rules[0].problem, Some(RuleProblem::ChangedElsewhere));
    assert_eq!(page.rules[0].rule.tests, [has("theirs")]);
    assert_eq!(bench.microsoft.asked("PATCH"), 0);
}

/// It takes the rule and leaves one of its conditions out: it fits more mail than the user wrote, and they are told, also when it can't be
/// asked for the folder.
/// Microsoft names some people of an organisation by an address of Exchange's own: it goes back as it came.
#[tokio::test]
async fn exchange_s_own_address_goes_back_unchanged() {
    const BOSS: &str =
        "/O=EXAMPLE/OU=EXCHANGE ADMINISTRATIVE GROUP (FYDIBOHF23SPDLT)/CN=RECIPIENTS/CN=0A1B-BOSS";
    let mut bench = Bench::at_microsoft().await;
    let person = json!([{"emailAddress": {"name": "Oskar Falk", "address": BOSS}}]);
    bench
        .microsoft
        .put("Boss", "x", &json!({"markAsRead": true}));
    bench.microsoft.state().rules[0]["conditions"] = json!({"fromAddresses": person});
    bench.open();
    let row = bench.settled().await.rules.remove(0);
    let people = row.rule.tests[0].people();
    assert_eq!(
        (people[0].name.as_str(), people[0].address.as_str()),
        ("Oskar Falk", BOSS)
    );
    let rule = Rule {
        name: "The boss".to_owned(),
        ..row.rule
    };
    let known = bench.seen(row.id).await;
    bench.save(known, rule, false);
    assert!(matches!(bench.answer().await, RulesEvent::Saved { .. }));
    bench
        .page(|page| page.rules[0].name == "The boss" && !page.rules[0].is_waiting)
        .await;
    let there = bench.microsoft.rules().remove(0);
    assert_eq!(there["displayName"], "The boss");
    assert_eq!(
        there["conditions"]["fromAddresses"][0]["emailAddress"]["address"],
        BOSS
    );
}

#[tokio::test]
async fn a_condition_the_server_leaves_out_is_said() {
    for hides_folders in [false, true] {
        let mut bench = Bench::at_microsoft().await;
        {
            let mut state = bench.microsoft.state();
            state.leaves_out = Some("senderContains");
            state.hides_folders = hides_folders;
        }
        let mut rule = bench.rule("Travel", has("booking"));
        rule.tests.push(RuleTest::FromHas(vec!["boss".to_owned()]));
        let id = bench.saved(rule).await;
        let look = async {
            loop {
                let rule = bench.store.rule(id).await.unwrap().unwrap();
                if rule.is_sent {
                    return rule;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let rule = tokio::time::timeout(PATIENCE, look)
            .await
            .expect("not sent");
        assert_eq!(rule.problem, Some(RuleProblem::TakenDifferently));
        assert_eq!(rule.rule.tests, [has("booking")]);
    }
}

#[tokio::test]
async fn a_rule_made_elsewhere_that_forwards_is_only_shown() {
    let mut bench = Bench::at_microsoft().await;
    let forward =
        json!({"forwardTo": [{"emailAddress": {"name": "Eve", "address": "eve@example.net"}}]});
    bench.microsoft.put("Away", "x", &forward);
    bench.open();
    let row = bench.settled().await.rules[0].clone();
    assert_eq!(row.lock, Some(RuleLock::Forwards));
    assert!(row.can_switch && row.can_delete && !row.can_run_now);
    bench.save(
        Some((row.id, row.version)),
        bench.rule("Mine", has("x")),
        false,
    );
    assert_eq!(bench.answer().await, RulesEvent::Gone);
    bench.send(RulesCommand::RunNow { id: row.id });
    assert_eq!(bench.answer().await, RulesEvent::Gone);
    bench.send(RulesCommand::Switch {
        id: row.id,
        is_on: false,
    });
    bench
        .page(|page| !page.rules[0].is_on && !page.rules[0].is_waiting)
        .await;
    let there = &bench.microsoft.rules()[0];
    assert!(there["isEnabled"] == false && there["actions"] == forward);
}

/// Whatever a rule of my-mail does, Microsoft is never asked to send mail on or to delete it for good.
#[tokio::test]
async fn no_rule_made_here_forwards() {
    let mut bench = Bench::at_microsoft().await;
    let mut rule = bench.rule("Travel", has("booking"));
    rule.actions.extend([
        RuleAction::CopyTo(bench.folder()),
        RuleAction::MarkRead,
        RuleAction::SetImportance(my_mail_model::Importance::High),
        RuleAction::Categorise(vec!["Trips".to_owned()]),
    ]);
    for action in &rule.actions {
        // A new action has to be looked at here: does it send mail anywhere?
        match action {
            RuleAction::MoveTo(_)
            | RuleAction::CopyTo(_)
            | RuleAction::Delete
            | RuleAction::MarkRead
            | RuleAction::SetImportance(_)
            | RuleAction::Categorise(_)
            | RuleAction::Flag => {}
        }
    }
    bench.saved(rule).await;
    bench
        .saved(Rule {
            actions: vec![RuleAction::Delete],
            ..bench.rule("Away", has("old"))
        })
        .await;
    bench.open();
    bench
        .page(|page| page.rules.len() == 2 && page.rules.iter().all(|rule| !rule.is_waiting))
        .await;
    let known = [
        "moveToFolder",
        "copyToFolder",
        "markAsRead",
        "markImportance",
        "assignCategories",
        "delete",
    ];
    let mut done = Vec::new();
    for rule in bench.microsoft.rules() {
        let actions = rule["actions"].as_object().unwrap();
        done.extend(actions.keys().cloned());
    }
    done.sort();
    let mut known = known.map(str::to_owned);
    known.sort();
    assert_eq!(done, known);
}

// ----- At Google -----

#[tokio::test]
async fn at_google_a_rule_is_a_filter_or_runs_here() {
    let gmail = FakeGmail::start().await;
    gmail.add_label("Travel");
    // Nobody waits for the next minute.
    let budget = QuotaBudget::new(u32::MAX, 0);
    let config = GmailConfig::default()
        .with_endpoint(gmail.endpoint())
        .with_budget(budget);
    let server = Server::Gmail(Box::new(config), AnyTokens::new(gmail.tokens()));
    let mut bench = Bench::with(server, "all-mail").await;
    bench.open();
    assert_eq!(bench.settled().await.server, Some(RulesAt::Google));
    let mut travel = bench.rule("", has("booking"));
    let label = RuleAction::Categorise(vec!["Travel".to_owned()]);
    travel.actions.push(label);
    let id = bench.saved(travel.clone()).await;
    let page = bench
        .page(|page| page.rules.len() == 1 && !page.rules[0].is_waiting)
        .await;
    let row = &page.rules[0];
    assert!(
        row.name.is_empty() && row.runs == RuleHome::Google,
        "{row:?}"
    );
    // It comes back as it was made.
    let kept = bench.store.rule(id).await.unwrap().unwrap();
    assert!(kept.rule.is_like(&travel), "{kept:?}");
    // Off is deleted there and kept here.
    let filters = || {
        let asked = gmail.take_asked();
        asked
            .iter()
            .filter(|asked| asked.path.contains("filters") && asked.method != "GET")
            .count()
    };
    assert_eq!(filters(), 1);
    bench.send(RulesCommand::Switch { id, is_on: false });
    bench
        .page(|page| page.rules.len() == 1 && !page.rules[0].is_on && !page.rules[0].is_waiting)
        .await;
    assert_eq!(filters(), 1);
    // Google does not take it again: the switch goes back.
    gmail.fail(
        "POST settings/filters",
        1,
        Fault::status(400, "invalidArgument"),
    );
    bench.send(RulesCommand::Switch { id, is_on: true });
    let page = bench.page(|page| page.rules[0].problem.is_some()).await;
    assert!(!page.rules[0].is_on && page.rules[0].problem == Some(RuleProblem::Refused));
    bench.send(RulesCommand::TryAgain { id });
    bench
        .page(|page| {
            page.rules[0].is_on && !page.rules[0].is_waiting && page.rules[0].problem.is_none()
        })
        .await;
    // What Google can't do runs here.
    let text = bench.rule("Text", RuleTest::TextHas(vec!["gate".to_owned()]));
    bench.saved(text).await;
    let page = bench.page(|page| page.rules.len() == 2).await;
    assert_eq!(page.rules[1].runs, RuleHome::Here);
}

/// A filter somebody made in Gmail that gives a label and skips the Inbox.
#[tokio::test]
async fn a_filter_made_at_google_names_its_label() {
    let gmail = FakeGmail::start().await;
    let label = gmail.add_label("Travel");
    gmail.add_filter(&json!({
        "criteria": {"subject": "ferry"},
        "action": {"addLabelIds": [label.as_str()], "removeLabelIds": ["INBOX"]}
    }));
    let config = GmailConfig::default()
        .with_endpoint(gmail.endpoint())
        .with_budget(QuotaBudget::new(u32::MAX, 0));
    let server = Server::Gmail(Box::new(config), AnyTokens::new(gmail.tokens()));
    let mut bench = Bench::with(server, "all-mail").await;
    bench.open();
    let page = bench.page(|page| page.rules.len() == 1).await;
    let row = &page.rules[0];
    assert!(row.lock.is_none() && row.problem.is_none());
    assert!(
        row.sentence.ends_with("category Travel · move to all-mail"),
        "{}",
        row.sentence
    );
    let kept = bench.store.rule(row.id).await.unwrap().unwrap();
    assert_eq!(
        kept.rule.actions,
        [
            RuleAction::Categorise(vec!["Travel".to_owned()]),
            RuleAction::MoveTo(RuleFolder {
                name: FolderName::new("all-mail"),
                ..bench.folder()
            })
        ]
    );
}

// ----- On this computer -----

#[tokio::test]
async fn new_mail_is_sorted_here_once() {
    let mut bench = Bench::new(Server::Other).await;
    let old = bench.arrives("old", "Booking of old").await;
    bench.open();
    let id = bench.saved(bench.rule("Travel", has("booking"))).await;
    let page = bench.page(|page| page.rules.len() == 1).await;
    assert_eq!((page.server, page.rules[0].runs), (None, RuleHome::Here));
    assert_eq!(page.state, RulesState::Ready);
    let one = bench.arrives("one", "Your booking").await;
    let other = bench.arrives("two", "Lunch").await;
    bench.moved(&[one]).await;
    bench.all_sorted().await;
    assert_eq!(bench.folder_of(other).await, bench.inbox);
    assert_eq!(bench.folder_of(old).await, bench.inbox);
    // What came while my-mail was closed is sorted at the next start.
    bench.stop().await;
    let late = bench.arrives("late", "Booking again").await;
    bench.start();
    bench.moved(&[late]).await;
    // Off: nothing is sorted.
    bench.send(RulesCommand::Switch { id, is_on: false });
    bench.open();
    bench
        .page(|page| page.rules.first().is_some_and(|rule| !rule.is_on))
        .await;
    let off = bench.arrives("off", "Booking off").await;
    bench.all_sorted().await;
    assert_eq!(bench.folder_of(off).await, bench.inbox);
}

/// Two rules delete mail: one looks for somebody in a way that fits nobody, the other for a size no message has. Both came from another my-mail or
/// were made elsewhere, so the editor would not have taken them.
#[tokio::test]
async fn a_rule_that_never_acted_is_saved_and_does_not_begin_to() {
    let mut bench = Bench::new(Server::Other).await;
    bench.open();
    let dead = RuleTest::FromHas(vec!["Green <green@example.com>".to_owned()]);
    let size = RuleTest::Size {
        least: Some(9),
        most: Some(5),
    };
    for test in [dead, size] {
        let mut rule = bench.rule("Never", test);
        rule.actions = vec![RuleAction::Delete];
        rule.exceptions = vec![has("booking  odd")];
        let id = bench.saved(bench.rule("Never", has("later"))).await;
        let stored = rule.to_stored().unwrap();
        bench.execute(&format!(
            "UPDATE rules SET rule = '{stored}' WHERE id = {}",
            id.raw()
        ));
        let before = bench.store.rule(id).await.unwrap().unwrap();
        assert_eq!(before.rule, rule);
        bench.save(bench.seen(id).await, rule.clone(), false);
        let account = bench.account;
        let is_new = false;
        assert_eq!(
            bench.answer().await,
            RulesEvent::Saved {
                account,
                id,
                is_new
            }
        );
        assert_eq!(bench.store.rule(id).await.unwrap().unwrap(), before);
        // With a change it has to be right.
        rule.one_is_enough = true;
        bench.save(bench.seen(id).await, rule.clone(), false);
        let mistakes = vec![RuleMistake::CannotMatch(my_mail_model::RuleLine::Test(0))];
        assert_eq!(
            bench.answer().await,
            RulesEvent::NotSaved { account, mistakes }
        );
        assert_eq!(bench.store.rule(id).await.unwrap().unwrap(), before);
        // The line that was not touched is kept to the last letter.
        rule.tests = vec![has("a  b")];
        bench.save(bench.seen(id).await, rule.clone(), false);
        assert!(matches!(bench.answer().await, RulesEvent::Saved { .. }));
        let now = bench.store.rule(id).await.unwrap().unwrap().rule;
        assert!(now.exceptions == rule.exceptions && now.tests == [has("a b")]);
    }
}

#[tokio::test]
async fn a_text_is_read_when_a_rule_needs_it() {
    let mut bench = Bench::at_microsoft().await;
    let mut rule = bench.rule("Gates", RuleTest::TextHas(vec!["gate".to_owned()]));
    // A flag is nothing Microsoft's rules do, so it runs here.
    rule.actions.push(RuleAction::Flag);
    bench.saved(rule).await;
    let texts = |all: &[(&str, u16, &str)]| {
        let own = |(id, status, text): &(&str, u16, &str)| {
            ((*id).to_owned(), *status, (*text).to_owned())
        };
        bench.microsoft.state().texts = all.iter().map(own).collect();
    };
    texts(&[
        ("yes", 200, "<p>Your <b>Gate</b> is 12</p>"),
        ("no", 200, "<p>Lunch</p><style>.gate{}</style>"),
        ("bad", 400, ""),
    ]);
    let yes = bench.arrives("yes", "a").await;
    let no = bench.arrives("no", "b").await;
    bench.moved(&[yes]).await;
    assert_eq!(bench.folder_of(no).await, bench.inbox);
    let bad = bench.arrives("bad", "c").await;
    bench.open();
    let page = bench
        .page(|page| {
            page.rules
                .first()
                .is_some_and(|rule| rule.problem.is_some())
        })
        .await;
    assert_eq!(page.rules[0].problem, Some(RuleProblem::TextUnread));
    bench.all_sorted().await;
    assert_eq!(bench.folder_of(bad).await, bench.inbox);
    assert_eq!(bench.microsoft.asked("text bad"), 3);
    // Without a connection it waits, and is no failure.
    bench.network.send_replace(Connectivity::Offline);
    let later = bench.arrives("later", "d").await;
    tokio::time::sleep(PACE.again * 3).await;
    let state = bench.store.mails_for_rules(vec![later]).await.unwrap();
    assert!(state[0].is_in_inbox);
    // Meanwhile somebody puts another one away: that is where it stays.
    let away = bench.arrives("away", "e").await;
    let private = add_folder(&bench.store, bench.account, "private", FolderRole::Regular).await;
    let message = RemoteMessage {
        subject: Subject::new("e"),
        ..remote("away", Timestamp::now().unix_millis())
    };
    assert_eq!(put(&bench.store, private, message).await, away);
    bench
        .microsoft
        .state()
        .texts
        .push(("away".to_owned(), 200, "<p>Gate</p>".to_owned()));
    bench
        .microsoft
        .state()
        .texts
        .push(("later".to_owned(), 200, "<p>Gate</p>".to_owned()));
    bench.network.send_replace(Connectivity::Online);
    bench.moved(&[later]).await;
    bench.all_sorted().await;
    assert_eq!(bench.folder_of(away).await, private);
    assert_eq!(bench.microsoft.asked("text away"), 0);
}

/// A rule that moves and flags by a word in the text, and one after it that deletes everything.
async fn gates_then_delete(bench: &mut Bench) -> RuleId {
    let mut gates = bench.rule("Gates", RuleTest::TextHas(vec!["gate".to_owned()]));
    gates.actions.push(RuleAction::Flag);
    let id = bench.saved(gates).await;
    bench
        .saved(Rule {
            tests: Vec::new(),
            actions: vec![RuleAction::Delete, RuleAction::Flag],
            ..bench.rule("Rest", has("x"))
        })
        .await;
    add_folder(
        &bench.store,
        bench.account,
        "trash",
        FolderRole::DeletedItems,
    )
    .await;
    id
}

/// The server never gives the text. The rule after it would delete the message, so it stays.
#[tokio::test]
async fn mail_nobody_can_read_is_not_left_to_the_next_rule() {
    let mut bench = Bench::at_microsoft().await;
    gates_then_delete(&mut bench).await;
    bench
        .microsoft
        .state()
        .texts
        .push(("bad".to_owned(), 400, String::new()));
    let bad = bench.arrives("bad", "a").await;
    bench.all_sorted().await;
    assert_eq!(bench.folder_of(bad).await, bench.inbox);
    // Both are written in one step, so nobody has to wait for the second.
    assert_eq!(
        bench.problems().await,
        [Some(RuleProblem::TextUnread), None]
    );
}

/// The disk doesn't take the note, or my-mail ends right before it: then the message isn't sorted either, and both come later.
#[tokio::test]
async fn a_message_is_not_sorted_without_the_note_that_belongs_to_it() {
    let mut bench = Bench::at_microsoft().await;
    gates_then_delete(&mut bench).await;
    let refused = ("bad".to_owned(), 400, String::new());
    bench.microsoft.state().texts.push(refused);
    bench.execute(
        "CREATE TRIGGER refuse BEFORE UPDATE OF problem ON rules WHEN NEW.problem IS NOT NULL \
         BEGIN SELECT RAISE(FAIL, 'full'); END;",
    );
    let bad = bench.arrives("bad", "a").await;
    let asked = async {
        while bench.microsoft.asked("text bad") < 3 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, asked)
        .await
        .expect("the text was not asked for");
    // The step after the last answer has its time.
    tokio::time::sleep(PACE.again).await;
    let far = Timestamp::from_unix_millis(i64::MAX);
    let (waiting, _) = bench.store.rule_mail(bench.account, 10, far).await.unwrap();
    assert_eq!(
        waiting.iter().map(|mail| mail.id).collect::<Vec<_>>(),
        [bad]
    );
    assert_eq!(bench.problems().await, [None, None]);

    bench.stop().await;
    bench.execute("DROP TRIGGER refuse;");
    bench.start();
    bench.all_sorted().await;
    assert_eq!(bench.folder_of(bad).await, bench.inbox);
    assert_eq!(
        bench.problems().await,
        [Some(RuleProblem::TextUnread), None]
    );
}

/// The account has to be signed in again: that is no failure of a text. Mail waits, however long it takes, and is sorted afterwards.
#[tokio::test]
async fn mail_waits_for_an_account_that_has_to_sign_in() {
    let mut bench = Bench::at_microsoft().await;
    gates_then_delete(&mut bench).await;
    let text = ("one".to_owned(), 401, "<p>Gate 12</p>".to_owned());
    bench.microsoft.state().texts.push(text);
    let one = bench.arrives("one", "a").await;
    let asked = async {
        while bench.microsoft.asked("text one") < 8 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, asked)
        .await
        .expect("it was given up");
    assert_eq!(bench.folder_of(one).await, bench.inbox);
    let rules = bench.store.rules(bench.account).await.unwrap();
    assert!(rules.iter().all(|rule| rule.problem.is_none()));
    let later = Timestamp::from_unix_millis(Timestamp::now().unix_millis() + 60_000);
    let (waiting, _) = bench
        .store
        .rule_mail(bench.account, 9, later)
        .await
        .unwrap();
    assert_eq!((waiting.len(), waiting[0].tries), (1, 0));
    bench.microsoft.state().texts[0].1 = 200;
    bench.moved(&[one]).await;
}

/// The user writes something else while the text is on its way.
#[tokio::test]
async fn a_rule_that_is_changed_while_it_sorts_does_what_it_says_now() {
    let mut bench = Bench::at_microsoft().await;
    let mut gates = bench.rule("Gates", RuleTest::TextHas(vec!["gate".to_owned()]));
    gates.actions.push(RuleAction::Flag);
    let id = bench.saved(gates.clone()).await;
    {
        let mut state = bench.microsoft.state();
        state.slow_texts = true;
        for one in ["one", "two"] {
            state
                .texts
                .push((one.to_owned(), 200, "<p>Gate</p>".to_owned()));
        }
    }
    let one = bench.arrives("one", "a").await;
    let asked = async {
        while bench.microsoft.asked("text one") == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, asked).await.unwrap();
    gates.tests = vec![has("nothing like it")];
    let seen = bench.seen(id).await;
    bench.save(seen, gates, false);
    bench.all_sorted().await;
    assert_eq!(bench.folder_of(one).await, bench.inbox);
}

/// The message is excepted while its text is on its way: by a category, which only the user gives.
#[tokio::test]
async fn what_is_excepted_while_its_text_loads_is_not_deleted() {
    let mut bench = Bench::at_microsoft().await;
    add_folder(
        &bench.store,
        bench.account,
        "trash",
        FolderRole::DeletedItems,
    )
    .await;
    let keep = my_mail_model::CategoryName::new("Keep").unwrap();
    let mut gates = bench.rule("Gates", RuleTest::TextHas(vec!["gate".to_owned()]));
    gates.exceptions = vec![RuleTest::InCategory(vec!["Keep".to_owned()])];
    // Microsoft can't flag, so it runs here.
    gates.actions = vec![RuleAction::Flag, RuleAction::Delete];
    let id = bench.saved(gates).await;
    {
        let mut state = bench.microsoft.state();
        state.slow_texts = true;
        for one in ["one", "two"] {
            state
                .texts
                .push((one.to_owned(), 200, "<p>Gate</p>".to_owned()));
        }
    }
    let asked = async |bench: &Bench, what: &str, times: usize| {
        let asked = async {
            while bench.microsoft.asked(what) < times {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(PATIENCE, asked).await.unwrap();
    };
    let mark = async |bench: &Bench, id: MessageId| {
        let add = vec![keep.clone()];
        let remove = Vec::new();
        let action = MailAction::Categories { add, remove };
        let chosen = my_mail_store::Chosen::Messages(vec![id]);
        bench.store.act(chosen, action).await.unwrap();
    };
    let one = bench.arrives("one", "a").await;
    asked(&bench, "text one", 1).await;
    mark(&bench, one).await;
    bench.all_sorted().await;
    assert_eq!(bench.folder_of(one).await, bench.inbox);

    // The same when the user runs it: one is excepted already, the other while its text loads.
    bench.send(RulesCommand::Switch { id, is_on: false });
    let two = bench.arrives("two", "a").await;
    bench.send(RulesCommand::RunNow { id });
    asked(&bench, "text two", 1).await;
    mark(&bench, two).await;
    let ran = bench.answer().await;
    assert!(
        matches!(ran, RulesEvent::Ran { messages: 0, .. }),
        "{ran:?}"
    );
    assert_eq!(bench.folder_of(two).await, bench.inbox);
}

/// The rule may go to the server, and there anybody could read the word.
#[tokio::test]
async fn a_rule_like_a_message_takes_no_word_of_a_hidden_subject() {
    let mut bench = Bench::new(Server::Other).await;
    let message = bench.arrives("one", "...").await;
    let note = my_mail_store::OpenedNote {
        protection: my_mail_model::MessageProtection::Encrypted,
        subject: Some(my_mail_model::Subject::new("Booking")),
        hides_subject: true,
        key: None,
    };
    assert!(bench.store.note_opened(message, note).await.unwrap());
    bench.send(RulesCommand::Like {
        request: 1,
        message,
    });
    let RulesEvent::Like {
        like: Some(like), ..
    } = bench.answer().await
    else {
        panic!()
    };
    assert_eq!(like.word, None);
    assert!(like.from.is_some());
}

#[tokio::test]
async fn running_on_the_inbox_is_one_step_the_user_can_undo() {
    let mut bench = Bench::new(Server::Other).await;
    let one = bench.arrives("one", "Booking 1").await;
    let two = bench.arrives("two", "Booking 2").await;
    let other = bench.arrives("three", "Lunch").await;
    let rule = bench.rule("Travel", has("booking"));
    bench.send(RulesCommand::Find {
        account: bench.account,
        request: 7,
        rule: rule.clone(),
    });
    let found = bench.answer().await;
    let RulesEvent::Found {
        request: 7,
        messages,
        first,
        unread: 0,
    } = found
    else {
        panic!("{found:?}")
    };
    assert!(messages.len() == 2 && messages.contains(&one) && messages.contains(&two));
    let subjects: Vec<&str> = first.iter().map(|one| one.subject.as_str()).collect();
    assert!(
        subjects.len() == 2 && subjects.contains(&"Booking 1") && subjects.contains(&"Booking 2")
    );
    // What a rule for mail like the first could look for.
    bench.send(RulesCommand::Like {
        request: 8,
        message: one,
    });
    let RulesEvent::Like {
        request: 8,
        like: Some(like),
    } = bench.answer().await
    else {
        panic!()
    };
    assert_eq!(like.account, bench.account);
    assert_eq!(like.word.as_deref(), Some("booking"));
    assert!(like.from.is_some_and(|from| from.address.contains('@')));
    assert!(!format!("{:?}", first[0]).contains("Booking"));
    bench.save(None, rule, true);
    let RulesEvent::Saved { id, .. } = bench.answer().await else {
        panic!()
    };
    let RulesEvent::Ran {
        messages: 2, step, ..
    } = bench.answer().await
    else {
        panic!()
    };
    bench.moved(&[one, two]).await;
    assert_eq!(bench.folder_of(other).await, bench.inbox);
    // Undo takes back both, the rule and what it did.
    bench.send(RulesCommand::UndoMade { id, step });
    bench.open();
    bench.page(|page| page.rules.is_empty()).await;
    let back = async {
        while bench.folder_of(one).await != bench.inbox || bench.folder_of(two).await != bench.inbox
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, back)
        .await
        .expect("they did not come back");
}

#[tokio::test]
async fn a_run_reads_kept_texts_and_can_be_stopped() {
    let mut bench = Bench::new(Server::Other).await;
    let known = bench.arrives("known", "a").await;
    bench.arrives("unknown", "b").await;
    let body = KeptBody {
        kind: BodyKind::Text,
        content: "Your GATE".to_owned(),
        reply_to: Vec::new(),
        bcc: Vec::new(),
        web_link: None,
        attachments: Vec::new(),
        meeting: None,
    };
    keep(&bench.store, known, body).await;
    let rule = bench.rule("Gates", RuleTest::TextHas(vec!["gate".to_owned()]));
    let id = bench.saved(rule).await;
    bench.send(RulesCommand::RunNow { id });
    let ran = bench.answer().await;
    assert!(
        matches!(
            ran,
            RulesEvent::Ran {
                messages: 1,
                unread: 1,
                step: Some(_),
                ..
            }
        ),
        "{ran:?}"
    );
    bench.moved(&[known]).await;
    // The hub hears both before it does anything: nothing was changed.
    let third = bench.arrives("third", "c").await;
    bench.send(RulesCommand::RunNow { id });
    bench.send(RulesCommand::Stop);
    assert_eq!(bench.answer().await, RulesEvent::Stopped { id });
    assert_eq!(bench.folder_of(third).await, bench.inbox);
}

#[tokio::test]
async fn a_rule_that_cannot_be_kept_says_why() {
    let mut bench = Bench::new(Server::Other).await;
    let account = bench.account;
    let mut rule = bench.rule("Copy", has(""));
    bench.send(RulesCommand::Check {
        account,
        request: 3,
        rule: rule.clone(),
    });
    let RulesEvent::Checked {
        request: 3,
        checked,
    } = bench.answer().await
    else {
        panic!()
    };
    assert_eq!(checked.runs, None);
    bench.save(None, rule.clone(), false);
    let mistakes = vec![RuleMistake::Empty(my_mail_model::RuleLine::Test(0))];
    assert_eq!(
        bench.answer().await,
        RulesEvent::NotSaved { account, mistakes }
    );
    rule.tests = vec![has("x")];
    rule.actions = vec![RuleAction::CopyTo(bench.folder())];
    bench.save(None, rule, false);
    let mistakes = vec![RuleMistake::RunsNowhere];
    assert_eq!(
        bench.answer().await,
        RulesEvent::NotSaved { account, mistakes }
    );
    let id = RuleId::from_raw(99).unwrap();
    for command in [
        RulesCommand::Switch { id, is_on: true },
        RulesCommand::Delete { id },
        RulesCommand::RunNow { id },
        RulesCommand::UndoDelete { id },
    ] {
        bench.send(command);
        assert_eq!(bench.answer().await, RulesEvent::Gone);
    }
    // An account that is not here has no rules to show.
    let nobody: AccountId = "00000000-0000-4000-8000-0000000000ff".parse().unwrap();
    bench.send(RulesCommand::Open { account: nobody });
    let page = bench.page(|page| page.account == nobody).await;
    assert!(
        matches!(page.state, RulesState::Unavailable(problem) if problem.reason == ProblemReason::SignInAgain)
    );
}

#[tokio::test]
async fn a_folder_that_is_gone_is_said_and_mail_stays() {
    let mut bench = Bench::new(Server::Other).await;
    bench.saved(bench.rule("Travel", has("booking"))).await;
    let page = my_mail_store::FolderPage {
        changes: vec![my_mail_store::FolderChange::Remove(
            "travel".parse().unwrap(),
        )],
        cursor: DeltaCursor::Done("folders".parse().unwrap()),
    };
    bench
        .store
        .apply_folder_page(bench.account, page)
        .await
        .unwrap();
    let one = bench.arrives("one", "Booking").await;
    bench.open();
    let page = bench
        .page(|page| {
            page.rules
                .first()
                .is_some_and(|rule| rule.problem.is_some())
        })
        .await;
    assert_eq!(page.rules[0].problem, Some(RuleProblem::FolderGone));
    assert_eq!(
        page.rules[0].sentence,
        "Subject has “booking” · move to Travel"
    );
    bench.all_sorted().await;
    assert_eq!(bench.folder_of(one).await, bench.inbox);
}

/// The folder was deleted: it lies in Deleted Items, and mail put into it would go with it. Nor does the next rule get the mail.
#[tokio::test]
async fn a_folder_in_the_bin_gets_no_mail() {
    let mut bench = Bench::new(Server::Other).await;
    add_folder(
        &bench.store,
        bench.account,
        "trash",
        FolderRole::DeletedItems,
    )
    .await;
    let id = bench.saved(bench.rule("Travel", has("booking"))).await;
    bench
        .saved(Rule {
            actions: vec![RuleAction::Delete],
            ..bench.rule("Rest", has("booking"))
        })
        .await;
    let deleted = bench.store.delete_folder(bench.travel).await.unwrap();
    assert!(deleted.unwrap().done.is_some());
    let one = bench.arrives("one", "Booking").await;
    bench.all_sorted().await;
    assert_eq!(bench.folder_of(one).await, bench.inbox);
    bench.open();
    let page = bench.page(|page| page.rules.len() == 2).await;
    let row = &page.rules[0];
    assert_eq!(row.problem, Some(RuleProblem::FolderGone));
    assert!(row.id == id && row.is_on && !row.can_run_now);
    bench.send(RulesCommand::RunNow { id });
    assert_eq!(bench.answer().await, RulesEvent::Gone);
}

#[test]
fn without_mail_every_question_has_an_answer() {
    let (events, mut heard) = mpsc::unbounded_channel();
    let events = EventSink::new(events);
    let account: AccountId = "00000000-0000-4000-8000-0000000000ff".parse().unwrap();
    let id = RuleId::from_raw(1).unwrap();
    answer_without_mail(&RulesCommand::Open { account }, &events);
    answer_without_mail(&RulesCommand::Switch { id, is_on: true }, &events);
    answer_without_mail(&RulesCommand::Close, &events);
    assert!(matches!(
        heard.try_recv(),
        Ok(Event::Rules(RulesEvent::Page(_)))
    ));
    assert!(matches!(
        heard.try_recv(),
        Ok(Event::Rules(RulesEvent::Gone))
    ));
    assert!(heard.try_recv().is_err());
}

/// Rules at Google and on mail servers are kept in another way than Microsoft's, by the account's own kind.
async fn add_other(store: &Store, access: NewAccess) -> AccountId {
    let (identity, can) = match &access {
        NewAccess::Imap { mail, .. } => (mail.mailbox().into(), MailAccess::Imap),
        _ => (
            Identity::Google("1101694844".parse().unwrap()),
            MailAccess::Gmail,
        ),
    };
    let new = NewAccount {
        identity,
        address: "ada@example.org".parse().unwrap(),
        display_name: DisplayName::new("Ada Example"),
        registration: AppRegistration::MyMail,
        access,
        capabilities: Some(Capabilities::of(can)),
        permissions: Permissions::default(),
        folders: ConfirmedFolders::default(),
    };
    store.add_account(new).await.unwrap().id
}

fn mail_servers() -> NewAccess {
    let server = |host: &str| {
        let port = 993.try_into().unwrap();
        MailServer::new(host, port, Encryption::Tls, "ada").unwrap()
    };
    let mail = MailServers::new(
        server("imap.example.org"),
        server("smtp.example.org"),
        Origin::Table,
    );
    NewAccess::Imap {
        mail: Box::new(mail),
        dav: Box::<DavServers>::default(),
    }
}

async fn keep(store: &Store, id: MessageId, body: KeptBody) {
    let revision = store.message_to_read(id).await.unwrap().unwrap().revision;
    store.keep_body(id, revision, Arc::new(body)).await.unwrap();
}

/// Review: whatever fails (`method`), a due deletion is asked for no more often than `again`, and happens once the server answers, while mail
/// goes on arriving.
#[tokio::test]
async fn review_a_due_deletion_waits_and_still_happens() {
    for (method, status, code) in [
        ("DELETE", 503, "ErrorServerBusy"),
        ("GET", 503, "ErrorServerBusy"),
        ("DELETE", 429, "ErrorTooManyRequests"),
    ] {
        let mut bench = Bench::at_microsoft().await;
        let id = bench.saved(bench.rule("Travel", has("booking"))).await;
        bench.open();
        bench.settled().await;
        bench.microsoft.fail(method, status, code, 100_000, false);
        bench.send(RulesCommand::Delete { id });
        tokio::time::sleep(Duration::from_millis(600)).await;
        let (before, begin) = (bench.microsoft.asked(method), tokio::time::Instant::now());
        tokio::time::sleep(Duration::from_secs(2)).await;
        let quiet = bench.microsoft.asked(method) - before;
        let quiet_for = begin.elapsed();
        let (before, begin) = (bench.microsoft.asked(method), tokio::time::Instant::now());
        for n in 0..100 {
            bench.arrives(&format!("m{n}"), "x").await;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let asked = bench.microsoft.asked(method) - before;
        // On a busy machine the mail takes longer to arrive, and that much longer it is asked.
        let asked_for = begin.elapsed();
        bench.microsoft.state().fails.clear();
        let begin = tokio::time::Instant::now();
        let mut n = 0;
        while !bench.microsoft.rules().is_empty() {
            assert!(
                begin.elapsed() < PATIENCE,
                "{method} {status}: never deleted"
            );
            n += 1;
            bench.arrives(&format!("n{n}"), "x").await;
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(
            asked as u128 * quiet_for.as_millis()
                <= (quiet + quiet / 3 + 2) as u128 * asked_for.as_millis(),
            "{method} {status}: asked {asked} times"
        );
    }
}

/// Review: a category given here, and one that comes from the server, while the text loads; moved, and moved and taken back.
#[tokio::test]
async fn review_a_message_that_changes_while_its_text_loads() {
    for which in 0..4 {
        let mut bench = Bench::at_microsoft().await;
        add_folder(
            &bench.store,
            bench.account,
            "trash",
            FolderRole::DeletedItems,
        )
        .await;
        let keep = my_mail_model::CategoryName::new("Keep").unwrap();
        let mut gates = bench.rule("Gates", RuleTest::TextHas(vec!["gate".to_owned()]));
        gates.exceptions = vec![RuleTest::InCategory(vec!["Keep".to_owned()])];
        gates.actions = vec![RuleAction::Delete, RuleAction::Flag];
        bench.saved(gates).await;
        {
            let mut state = bench.microsoft.state();
            state.slow_texts = true;
            state
                .texts
                .push(("one".to_owned(), 200, "<p>Gate</p>".to_owned()));
        }
        let one = bench.arrives("one", "a").await;
        while bench.microsoft.asked("text one") == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let chosen = my_mail_store::Chosen::Messages(vec![one]);
        let to_travel = MailAction::MoveTo(bench.travel);
        match which {
            0 => {
                let action = MailAction::Categories {
                    add: vec![keep],
                    remove: vec![],
                };
                bench.store.act(chosen, action).await.unwrap();
            }
            1 => {
                let now = RemoteMessage {
                    subject: Subject::new("a"),
                    categories: vec![keep],
                    ..remote("one", Timestamp::now().unix_millis())
                };
                put(&bench.store, bench.inbox, now).await;
            }
            2 => {
                bench.store.act(chosen, to_travel).await.unwrap();
            }
            _ => {
                bench.store.act(chosen, to_travel).await.unwrap();
                bench.store.undo(None).await.unwrap();
            }
        }
        bench.all_sorted().await;
        let at = bench.folder_of(one).await;
        eprintln!(
            "REVIEW {which}: inbox {} travel {}",
            at == bench.inbox,
            at == bench.travel
        );
        match which {
            0 | 1 => assert_eq!(at, bench.inbox, "{which}"),
            2 => assert_eq!(at, bench.travel),
            _ => {}
        }
    }
}
