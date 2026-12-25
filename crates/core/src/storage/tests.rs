//! The hub over a real store, with fake mailboxes.

use std::sync::atomic::{AtomicU64, Ordering};

use my_mail_model::{FolderId, FolderRole, MessageId, Timestamp};
use serde_json::{Value, json};
use tokio::task::JoinHandle;
use wiremock::{Mock, MockServer, matchers};

use super::*;
use crate::reading::tests::{
    Fake, Tokens, add_account, add_folder, error, file, graph, put, remote,
};
use crate::test_server::own_server;
use crate::{Events, KeepOffline};

const PATIENCE: Duration = Duration::from_secs(20);

struct Bench {
    fake: Fake,
    store: Store,
    account: AccountId,
    inbox: FolderId,
    mailboxes: watch::Sender<Mailboxes<Tokens>>,
    network: watch::Sender<Connectivity>,
    metered: watch::Sender<bool>,
    waited_for: watch::Sender<bool>,
    settings: watch::Sender<Settings>,
    inputs: mpsc::UnboundedSender<Input>,
    events: Events,
    hub: JoinHandle<()>,
    clock: i64,
    _server: MockServer,
    _dir: tempfile::TempDir,
}

impl Bench {
    async fn new(free_space: FreeSpace) -> Self {
        let fake = Fake::default();
        let server = own_server().await;
        Mock::given(matchers::any())
            .respond_with(fake.clone())
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("data")).await.unwrap();
        let account = add_account(&store, 1).await;
        let inbox = add_folder(&store, account, "inbox", FolderRole::Inbox).await;
        let mailboxes = watch::Sender::new(vec![(account, Tokens::default())]);
        let network = watch::Sender::new(Connectivity::Offline);
        let metered = watch::Sender::new(false);
        let waited_for = watch::Sender::new(false);
        let settings = watch::Sender::new(Settings::default());
        let (tx, rx) = mpsc::unbounded_channel();
        let opened = open(Parts {
            store: store.clone(),
            clients: Clients::new(graph(&server), store.clone()),
            mailboxes: mailboxes.subscribe(),
            network: network.subscribe(),
            metered: metered.subscribe(),
            waited_for: waited_for.subscribe(),
            locks: Locks::default(),
            calendars: None,
            settings: settings.subscribe(),
            free_space,
            pace: Pace {
                first: Duration::ZERO,
                between: Duration::from_millis(1),
                again: Duration::from_millis(50),
                tell: Duration::from_millis(20),
            },
            events: EventSink::new(tx),
        });
        Self {
            fake,
            store,
            account,
            inbox,
            mailboxes,
            network,
            metered,
            waited_for,
            settings,
            inputs: opened.inputs,
            events: Events::new(rx),
            hub: tokio::spawn(opened.run),
            clock: Timestamp::now().unix_millis() - 1_000_000,
            _server: server,
            _dir: dir,
        }
    }

    /// A message of `age` days with a file.
    async fn message(&mut self, name: &str, age: i64) -> MessageId {
        let mut body = crate::reading::tests::html_body("<p>text</p>");
        body["hasAttachments"] = json!(true);
        self.fake.json(&format!("/messages/{name}"), &body);
        let list: Value = json!([file("f", "plan.pdf", 4)]);
        self.fake.files(name, &list);
        self.fake.content(name, "f", b"plan");
        self.clock += 1000;
        let mut message = remote(name, self.clock - age * 86_400_000);
        message.has_attachments = true;
        put(&self.store, self.inbox, message).await
    }

    fn send(&self, command: StorageCommand) {
        self.inputs.send(Input::Command(command)).unwrap();
    }

    async fn event(&mut self) -> StorageEvent {
        let event = tokio::time::timeout(PATIENCE, self.events.recv()).await;
        match event.expect("an event in time").unwrap() {
            Event::Storage(event) => event,
            other => panic!("{other:?}"),
        }
    }

    async fn is_whole(&self, id: MessageId) -> bool {
        self.store
            .part(id, "f".parse().unwrap())
            .await
            .unwrap()
            .is_some()
    }

    async fn becomes_whole(&self, id: MessageId) {
        for _ in 0..1000 {
            if self.is_whole(id).await {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("it was not fetched");
    }

    /// Waits until this was asked for `times` times.
    async fn asks(&self, wanted: &str, times: usize) {
        for _ in 0..1000 {
            if self.fake.asked(wanted) >= times {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("{wanted} was not asked for {times} times");
    }

    async fn stop(self) {
        let (reply, done) = oneshot::channel();
        self.inputs.send(Input::Shutdown(reply)).unwrap();
        done.await.unwrap();
        self.hub.await.unwrap();
    }
}

/// Long enough for what is not to happen.
async fn a_while() {
    tokio::time::sleep(Duration::from_millis(250)).await;
}

#[tokio::test]
async fn newer_mail_is_kept_whole_while_nothing_is_in_the_way() {
    let mut bench = Bench::new(|_| Some(NEARLY_FULL)).await;
    let old = bench.message("old", 200).await;
    let new = bench.message("new", 1).await;
    let nothing = |bench: &Bench| {
        assert_eq!(bench.fake.asked("GET /messages/new"), 0);
    };
    a_while().await;
    nothing(&bench);
    bench.metered.send_replace(true);
    bench.network.send_replace(Connectivity::Online);
    a_while().await;
    nothing(&bench);
    bench.waited_for.send_replace(true);
    bench.metered.send_replace(false);
    a_while().await;
    nothing(&bench);
    bench.waited_for.send_replace(false);
    bench.becomes_whole(new).await;
    // Three months, and not again.
    a_while().await;
    assert!(!bench.is_whole(old).await);
    assert_eq!(bench.fake.asked("GET /messages/new"), 1);
    // News is fetched too.
    let next = bench.message("next", 0).await;
    bench.inputs.send(Input::Changed).unwrap();
    bench.becomes_whole(next).await;
    // A longer time fetches more, a shorter one removes at once.
    let keep = |bench: &Bench, keep| {
        bench
            .settings
            .send_modify(|settings| settings.keep_offline = keep);
    };
    keep(&bench, KeepOffline::Everything);
    bench.becomes_whole(old).await;
    keep(&bench, KeepOffline::OneMonth);
    for _ in 0..100 {
        if !bench.is_whole(old).await {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!bench.is_whole(old).await && bench.is_whole(new).await);
    bench.stop().await;
}

#[tokio::test]
async fn a_nearly_full_disk_is_said_and_nothing_is_fetched() {
    let mut bench = Bench::new(|_| Some(NEARLY_FULL - 1)).await;
    let id = bench.message("m", 1).await;
    bench.network.send_replace(Connectivity::Online);
    bench.send(StorageCommand::Query);
    let expected = StorageEvent::Space {
        accounts: vec![(bench.account, 0)],
        free: Some(NEARLY_FULL - 1),
        nearly_full: true,
        freed: false,
    };
    assert_eq!(bench.event().await, expected);
    a_while().await;
    assert!(!bench.is_whole(id).await);
}

#[tokio::test]
async fn space_is_told_while_the_page_is_open_and_freed() {
    let mut bench = Bench::new(|_| Some(NEARLY_FULL)).await;
    bench.message("m", 1).await;
    bench.send(StorageCommand::Query);
    bench.event().await;
    bench.network.send_replace(Connectivity::Online);
    let taken = loop {
        match bench.event().await {
            StorageEvent::Space { accounts, .. } if accounts[0].1 > "plan".len() as u64 => {
                break accounts[0].1;
            }
            StorageEvent::Space { freed, .. } => assert!(!freed),
            other => panic!("{other:?}"),
        }
    };
    a_while().await;
    while bench.events.try_recv().is_some() {}
    bench.send(StorageCommand::FreeUp);
    match bench.event().await {
        StorageEvent::Freed { bytes } => assert!(bytes >= taken),
        other => panic!("{other:?}"),
    }
    match bench.event().await {
        StorageEvent::Space {
            accounts, freed, ..
        } => {
            assert_eq!(accounts, [(bench.account, 0)]);
            assert!(freed, "what was there is fetched when it is opened");
        }
        other => panic!("{other:?}"),
    }
    // It stays free: what is there is not fetched again.
    a_while().await;
    assert_eq!(bench.fake.asked("GET /messages/m"), 1);
    // Choosing a time fetches it again.
    bench
        .settings
        .send_modify(|settings| settings.keep_offline = KeepOffline::OneYear);
    match bench.event().await {
        StorageEvent::Space { freed, .. } => assert!(!freed),
        other => panic!("{other:?}"),
    }
    bench.asks("GET /messages/m", 2).await;
    // A closed page hears nothing.
    bench.send(StorageCommand::Close);
    a_while().await;
    while bench.events.try_recv().is_some() {}
    bench.message("n", 0).await;
    bench.inputs.send(Input::Changed).unwrap();
    bench.asks("GET /messages/n", 1).await;
    a_while().await;
    assert_eq!(bench.events.try_recv(), None);
}

#[tokio::test]
async fn what_fails_is_left_or_tried_again() {
    let mut bench = Bench::new(|_| Some(NEARLY_FULL)).await;
    let good = bench.message("good", 2).await;
    let busy = bench.message("busy", 1).await;
    let bad = bench.message("bad", 0).await;
    let ok = crate::reading::tests::html_body("<p>text</p>");
    bench
        .fake
        .serve("GET", "/messages/bad", error(403, "ErrorAccessDenied"));
    bench
        .fake
        .serve("GET", "/messages/busy", error(503, "ServiceUnavailable"));
    bench.network.send_replace(Connectivity::Online);
    bench.asks("GET /messages/busy", 2).await;
    // It waits at the one that will come, not at the one that will not.
    assert_eq!(bench.fake.asked("GET /messages/bad"), 1);
    assert_eq!(bench.fake.asked("GET /messages/good"), 0);
    let mut ok = ok;
    ok["hasAttachments"] = json!(true);
    bench.fake.json("/messages/busy", &ok);
    bench.becomes_whole(busy).await;
    bench.becomes_whole(good).await;
    assert!(!bench.is_whole(bad).await);
    assert_eq!(bench.fake.asked("GET /messages/bad"), 1);
}

#[tokio::test]
async fn an_account_that_has_to_sign_in_is_left_alone_until_it_did() {
    static ASKED: AtomicU64 = AtomicU64::new(0);
    let mut bench = Bench::new(|_| {
        ASKED.fetch_add(1, Ordering::Relaxed);
        Some(NEARLY_FULL)
    })
    .await;
    let id = bench.message("m", 1).await;
    let tokens = bench.mailboxes.borrow()[0].1.clone();
    tokens.problem(Some(my_mail_graph::TokenProblem::SignInAgain));
    bench.network.send_replace(Connectivity::Online);
    a_while().await;
    // The disk is looked at before each try.
    let asked = ASKED.load(Ordering::Relaxed);
    assert!(asked > 0);
    a_while().await;
    assert_eq!(ASKED.load(Ordering::Relaxed), asked, "it does not go on");
    bench
        .mailboxes
        .send_replace(vec![(bench.account, Tokens::default())]);
    bench.becomes_whole(id).await;
    bench.stop().await;
}

#[test]
fn the_disk_says_how_much_room_there_is() {
    let dir = tempfile::tempdir().unwrap();
    assert!(free_space(dir.path()).is_some());
    assert_eq!(free_space(&dir.path().join("nowhere")), None);
}
