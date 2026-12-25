//! The contacts' engine with a real store, at each of the made-up servers the provider's own tests use: Microsoft Graph, Google, and two
//! `CardDAV` servers.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

#[allow(dead_code, reason = "the calendars' tests use the rest")]
#[path = "../../provider/tests/calendars/gate.rs"]
mod gate;
#[path = "common/fake.rs"]
mod graph;
#[allow(dead_code, reason = "the provider's tests use the rest")]
#[path = "../../provider/tests/contacts/world.rs"]
mod world;

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use gate::Gate;
use graph::FakeTokens;
use my_mail_dav::fake::Fault as DavFault;
use my_mail_gmail::sign_in::scope::GrantedScopes;
use my_mail_graph::GraphClient;
use my_mail_model::{
    AccountId, AccountKind, AppRegistration, ContactCall, ContactCard, ContactField, ContactWish,
    ContactWork, DisplayName, GroupKey, IdentityKey, Member, NewAccount, NewItemKey, PersonName,
    RemoteId, Timestamp,
};
use my_mail_provider::contacts::Contacts;
use my_mail_store::{
    ContactOrder, ContactsOf, ItemCall, ItemEnd, ItemState, ItemsAdded, NewItemChange, OpenContact,
    Store, WaitingItem, Waits, fields_changed_elsewhere,
};
use my_mail_sync::{
    Activity, Backoff, CalendarConfig, Connectivity, ContactEngine, ContactNotice, ContactParts,
    ProblemKind,
};
use tempfile::TempDir;
use tokio::sync::{mpsc, watch};
use world::{Elsewhere, Fake, Mishap, NEW_JOB, NEW_MOBILE, World};

/// Generous: a busy CI machine.
const PATIENCE: Duration = Duration::from_secs(60);

fn config() -> CalendarConfig {
    let mut config = CalendarConfig::contacts();
    config.soon = Duration::from_millis(20);
    config.changes_every = Duration::from_millis(100);
    config.stop_within = Duration::from_millis(300);
    config.fresh_for = Duration::ZERO;
    config.backoff = Backoff {
        first: Duration::from_millis(20),
        longest: Duration::from_millis(100),
    };
    config.offline_backoff = config.backoff;
    config
}

/// One account's engine with everything around it.
struct Bench {
    store: Store,
    /// Another bench can have the same store.
    dir: Arc<TempDir>,
    world: World,
    /// What stands before the server, in a world that is gated.
    gate: Option<Gate>,
    account: AccountId,
    config: CalendarConfig,
    network: watch::Sender<Connectivity>,
    /// So much later than it is, in milliseconds.
    ahead: Arc<AtomicI64>,
    is_shown: bool,
    engine: Option<ContactEngine>,
    sender: mpsc::UnboundedSender<(AccountId, ContactNotice)>,
    notices: mpsc::UnboundedReceiver<(AccountId, ContactNotice)>,
    heard: Vec<ContactNotice>,
}

impl Bench {
    async fn new(world: World) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        Self::at(store, Arc::new(dir), world, 1).await
    }

    /// Another account of the same computer.
    async fn beside(&self, world: World) -> Self {
        Self::at(self.store.clone(), Arc::clone(&self.dir), world, 2).await
    }

    async fn at(store: Store, dir: Arc<TempDir>, world: World, number: u8) -> Self {
        let person = format!("00000000-0000-0000-0000-0000000000{number:02}");
        let account = store
            .add_account(NewAccount::microsoft(
                IdentityKey {
                    tenant_id: "00000000-0000-0000-0000-0000000000aa".parse().unwrap(),
                    object_id: person.parse().unwrap(),
                },
                format!("me{number}@example.com").parse().unwrap(),
                DisplayName::new("Test Person"),
                AppRegistration::MyMail,
            ))
            .await
            .unwrap()
            .id;
        let (sender, notices) = mpsc::unbounded_channel();
        Self {
            store,
            dir,
            world,
            gate: None,
            account,
            config: config(),
            network: watch::Sender::new(Connectivity::Unknown),
            ahead: Arc::default(),
            is_shown: true,
            engine: None,
            sender,
            notices,
            heard: Vec::new(),
        }
    }

    /// A bench whose engine has read everything there is.
    async fn ready(world: World) -> Self {
        let mut bench = Self::new(world).await;
        bench.start();
        bench.is_current().await;
        bench
    }

    fn start(&mut self) {
        assert!(self.engine.is_none());
        let ahead = Arc::clone(&self.ahead);
        self.engine = Some(ContactEngine::start(ContactParts {
            account: self.account,
            contacts: self.world.client.clone(),
            store: self.store.clone(),
            network: self.network.subscribe(),
            notices: self.sender.clone(),
            is_open: false,
            is_shown: self.is_shown,
            config: self.config,
            clock: Arc::new(move || {
                let now = Timestamp::now().unix_millis();
                Timestamp::from_unix_millis(now + ahead.load(Ordering::SeqCst))
            }),
        }));
    }

    /// A bench at one of the four, whose requests can be held or lost one by one.
    async fn gated(which: usize) -> Self {
        let mut world = World::all().await.remove(which);
        let gate = match &world.fake {
            Fake::Microsoft(fake) => {
                let behind = format!("{}/v1.0", fake.server().uri());
                let gate = Gate::before(&behind.parse().unwrap()).await;
                let at = my_mail_graph::GraphEndpoint::at(gate.url()).unwrap();
                let config = fake.config().with_endpoint(at);
                let client = GraphClient::new(config, Arc::new(FakeTokens::default())).unwrap();
                world.client = Contacts::microsoft(client, AccountKind::WorkOrSchool);
                Some(gate)
            }
            Fake::Google(fake) => {
                // It says where it is nowhere but in what a developer sees of its settings.
                let shown = format!("{:?}", fake.contacts_config());
                let port = shown.split("port: Some(").nth(1).unwrap();
                let port = port.split(')').next().unwrap();
                let path = shown.split("path: \"").nth(1).unwrap();
                let path = path.split('"').next().unwrap();
                let behind = format!("http://127.0.0.1:{port}{path}");
                let gate = Gate::before(&behind.parse().unwrap()).await;
                let client = my_mail_google::ContactsClient::new(
                    fake.contacts_config().at(gate.url()),
                    fake.tokens(),
                );
                let granted = GrantedScopes::new("https://www.googleapis.com/auth/contacts");
                world.client = Contacts::google(client.unwrap(), &granted, true).unwrap();
                Some(gate)
            }
            Fake::Dav(_) => None,
        };
        let mut bench = Self::new(world).await;
        bench.gate = gate;
        bench
    }

    /// The request after so many others goes wrong, and no later one arrives until it recovers.
    fn cut_after(&self, after: usize, mishap: Mishap) {
        match (&self.gate, &self.world.fake) {
            (Some(gate), _) => gate.cut(after, mishap),
            (None, Fake::Dav(fake)) => {
                let fault = match mishap {
                    Mishap::LostAnswer => DavFault::LostAnswer,
                    Mishap::Refused | Mishap::Denied => DavFault::LostRequest,
                };
                fake.cut_after(after, fault);
            }
            _ => unreachable!(),
        }
    }

    fn recover(&self) {
        match (&self.gate, &self.world.fake) {
            (Some(gate), _) => gate.recover(),
            (None, Fake::Dav(fake)) => fake.recover(),
            _ => unreachable!(),
        }
    }

    /// No request arrives while it is held.
    fn hold(&self, is_held: bool) {
        let gate = self.gate.as_ref().unwrap();
        gate.close_from(is_held.then(|| gate.passed()));
    }

    /// Does something to the database behind the store's back.
    fn database(&self) -> rusqlite::Connection {
        let connection = rusqlite::Connection::open(self.dir.path().join("mail.db")).unwrap();
        connection.busy_timeout(PATIENCE).unwrap();
        connection
    }

    fn sql(&self, text: &str) {
        self.database().execute_batch(text).unwrap();
    }

    /// Every file with a large text is broken.
    fn break_files(&self) {
        let mut broken = 0;
        for directory in std::fs::read_dir(self.dir.path().join("bodies")).expect(self.world.name) {
            for file in std::fs::read_dir(directory.unwrap().path()).unwrap() {
                std::fs::write(file.unwrap().path(), "broken").unwrap();
                broken += 1;
            }
        }
        assert!(broken > 0, "{}: nothing is in a file", self.world.name);
    }

    async fn is_asked(&self) {
        let is_so = async |bench: &Self| {
            let waiting = bench.waiting().await;
            waiting.iter().any(|one| one.state == ItemState::Asked)
        };
        self.until("asked", is_so).await;
    }

    /// Until everything the user did is done, at the server too.
    async fn is_all_sent(&self) {
        let is_so = async |bench: &Self| bench.waiting().await.is_empty();
        self.until("all sent", is_so).await;
    }

    /// The change that waits for the user.
    async fn stopped(&self) -> WaitingItem {
        let is_stopped =
            |one: &WaitingItem| matches!(one.state, ItemState::Question | ItemState::Failed);
        let is_so = async |bench: &Self| bench.waiting().await.iter().any(is_stopped);
        self.until("stopped", is_so).await;
        self.waiting().await.into_iter().find(is_stopped).unwrap()
    }

    fn engine(&self) -> &ContactEngine {
        self.engine.as_ref().unwrap()
    }

    async fn stop(&mut self) {
        self.engine.take().unwrap().stop().await;
    }

    /// Waits for a notice, however many others come first.
    async fn hears(&mut self, what: &str, is_it: impl Fn(&ContactNotice) -> bool) -> ContactNotice {
        let found = tokio::time::timeout(PATIENCE, async {
            loop {
                let (account, notice) = self.notices.recv().await.unwrap();
                assert_eq!(account, self.account);
                self.heard.push(notice.clone());
                if is_it(&notice) {
                    return notice;
                }
            }
        });
        let Ok(found) = found.await else {
            panic!("{}: no {what}, but {:?}", self.world.name, self.heard);
        };
        found
    }

    async fn is_current(&mut self) {
        let is_it = |notice: &ContactNotice| {
            matches!(notice, ContactNotice::Status(status)
                if status.activity == Activity::UpToDate && status.synced_at.is_some())
        };
        self.hears("up to date", is_it).await;
    }

    async fn ends(&mut self, expected: ItemEnd) {
        let is_it = |notice: &ContactNotice| matches!(notice, ContactNotice::Change { .. });
        let end = self.hears("end of a change", is_it).await;
        let is_so = matches!(end, ContactNotice::Change { end, .. } if end == expected);
        assert!(
            is_so,
            "{}: {end:?} {:?}",
            self.world.name,
            self.waiting().await
        );
    }

    async fn until(&self, what: &str, mut is_so: impl AsyncFnMut(&Self) -> bool) {
        let wait = tokio::time::timeout(PATIENCE, async {
            while !is_so(self).await {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        let is_so = wait.await.is_ok();
        assert!(
            is_so,
            "{}: not {what}: {:?} {:?}",
            self.world.name,
            self.names().await,
            self.waiting().await
        );
    }

    async fn names(&self) -> Vec<String> {
        let rows = self
            .store
            .contact_list(ContactsOf::All, ContactOrder::FirstName, 0, 100);
        let rows = rows.await.unwrap();
        rows.into_iter().map(|row| row.name).collect()
    }

    async fn waiting(&self) -> Vec<WaitingItem> {
        self.store.waiting_items().await.unwrap()
    }

    async fn open(&self, name: &str) -> OpenContact {
        let rows = self
            .store
            .contact_list(ContactsOf::All, ContactOrder::FirstName, 0, 100);
        let rows = rows.await.unwrap();
        let row = rows.iter().find(|row| row.name == name).unwrap();
        let mut all = self.store.open_person(row.contact).await.unwrap();
        assert_eq!(all.len(), 1);
        all.remove(0)
    }

    /// The user does this, and the engine hears of it.
    async fn does(&self, work: ContactWork, from: Option<&OpenContact>) {
        let change = NewItemChange {
            account: self.account,
            call: ItemCall::Contact(ContactCall {
                place: self.world.place.clone(),
                work,
                at: Timestamp::now(),
            }),
            kept: from.map(|from| from.kept.clone().unwrap()),
        };
        let added = self.store.add_item_changes(vec![change], None).await;
        assert!(matches!(added.unwrap(), ItemsAdded::Step(_)));
        if let Some(engine) = &self.engine {
            engine.changed();
        }
    }

    async fn gives_job(&self, name: &str, job: &str) {
        let from = self.open(name).await;
        let wish = ContactWish {
            job_title: Some(job.to_owned()),
            ..ContactWish::default()
        };
        let work = ContactWork::Change {
            id: from.record.id.clone(),
            wish: Box::new(wish),
        };
        self.does(work, Some(&from)).await;
    }
}

fn mia() -> ContactWork {
    ContactWork::Create {
        key: NewItemKey::random(Timestamp::now()),
        card: Box::new(ContactCard {
            name: PersonName {
                given: "Mia".to_owned(),
                family: "Keller".to_owned(),
                ..PersonName::default()
            },
            notes: "Likes tea".to_owned(),
            ..ContactCard::default()
        }),
        groups: Vec::new(),
    }
}

fn job_at(world: &World, id: &RemoteId, job: &str) -> bool {
    let text = match &world.fake {
        Fake::Microsoft(fake) => {
            let mut mailbox = fake.mailbox();
            let title = mailbox.contacts().property(id.as_str(), "jobTitle");
            title.to_string()
        }
        Fake::Google(fake) => fake.person(id.as_str()).unwrap()["organizations"].to_string(),
        Fake::Dav(fake) => {
            let file = id.as_str().rsplit('/').next().unwrap();
            fake.text("people", file).unwrap()
        }
    };
    text.contains(job)
}

#[tokio::test]
async fn contacts_come_in_and_follow_the_server() {
    for world in World::all().await {
        let lena = world.put_lena();
        let sam = world.put_sam();
        let mut bench = Bench::ready(world).await;
        assert_eq!(bench.names().await, ["Lena Fischer", "Sam Weber"]);
        bench.world.change_elsewhere(&lena, Elsewhere::Job);
        bench.world.delete_elsewhere(&sam);
        bench.engine().refresh();
        let is_so = async |bench: &Bench| {
            bench.names().await == ["Lena Fischer"]
                && bench.open("Lena Fischer").await.record.card.job_title == NEW_JOB
        };
        bench.until("what others did", is_so).await;
        // Whoever opens the contacts sees what is new, without asking.
        bench.world.put_sam();
        bench.engine().look(true);
        let is_so = async |bench: &Bench| bench.names().await.len() == 2;
        bench.until("read when it is opened", is_so).await;
        // Another run goes on from there.
        bench.stop().await;
        bench.start();
        bench.is_current().await;
        assert_eq!(bench.names().await.len(), 2);
        let shown = format!("{:?}", bench.heard);
        assert!(!shown.contains("Lena") && !shown.contains("example"));
    }
}

#[tokio::test]
async fn what_the_user_changed_reaches_the_server_once() {
    for world in World::all().await {
        let lena = world.put_lena();
        let mut bench = Bench::ready(world).await;
        bench.gives_job("Lena Fischer", "Director").await;
        assert_eq!(
            bench.open("Lena Fischer").await.record.card.job_title,
            "Director"
        );
        bench.ends(ItemEnd::Over).await;
        assert!(
            job_at(&bench.world, &lena, "Director"),
            "{}",
            bench.world.name
        );
        assert!(bench.world.spouse(&lena), "{}", bench.world.name);
        assert_eq!(bench.open("Lena Fischer").await.waits, Waits::Nothing);

        let work = ContactWork::Delete { id: lena };
        let from = bench.open("Lena Fischer").await;
        bench.does(work, Some(&from)).await;
        bench.ends(ItemEnd::Over).await;
        assert_eq!(bench.world.count(), 0, "{}", bench.world.name);
        assert!(bench.names().await.is_empty() && bench.waiting().await.is_empty());
    }
}

#[tokio::test]
async fn a_contact_whose_answer_is_lost_is_there_once() {
    for world in World::all().await {
        let mut bench = Bench::ready(world).await;
        bench.world.next_write(Mishap::LostAnswer);
        bench.does(mia(), None).await;
        bench.ends(ItemEnd::Over).await;
        assert_eq!(bench.world.count(), 1, "{}", bench.world.name);
        assert_eq!(bench.names().await, ["Mia Keller"]);
        let mia = bench.open("Mia Keller").await;
        assert_eq!(
            (mia.record.card.notes.as_str(), mia.waits),
            ("Likes tea", Waits::Nothing)
        );
    }
}

#[tokio::test]
async fn a_request_that_never_arrived_is_made_again() {
    for world in World::all().await {
        let lena = world.put_lena();
        let mut bench = Bench::ready(world).await;
        bench.world.next_write(Mishap::Refused);
        bench.gives_job("Lena Fischer", "Director").await;
        bench.ends(ItemEnd::Over).await;
        assert!(
            job_at(&bench.world, &lena, "Director"),
            "{}",
            bench.world.name
        );
    }
}

#[tokio::test]
async fn googles_new_contact_is_waited_for_and_not_made_twice() {
    let world = World::google().await;
    let Fake::Google(fake) = &world.fake else {
        unreachable!()
    };
    fake.delay_new_people();
    let mut bench = Bench::ready(world).await;
    bench.world.next_write(Mishap::LostAnswer);
    bench.does(mia(), None).await;
    // It is asked for once more, and then the server's own time is waited for.
    let waits_long = async |bench: &Bench| {
        let waiting = bench.waiting().await;
        let in_minutes = Timestamp::now().unix_millis() + 5 * 60_000;
        waiting.iter().any(|item| {
            item.state == ItemState::Ready
                && item
                    .retry_at
                    .is_some_and(|at| at.unix_millis() > in_minutes)
        })
    };
    bench.until("waiting for Google", waits_long).await;
    assert_eq!(bench.world.count(), 1);
    assert_eq!(bench.names().await, ["Mia Keller"]);
    let Fake::Google(fake) = &bench.world.fake else {
        unreachable!()
    };
    fake.show_delayed();
    bench.ahead.store(11 * 60_000, Ordering::SeqCst);
    bench.engine().woke();
    bench.ends(ItemEnd::Over).await;
    assert_eq!(bench.world.count(), 1);
}

#[tokio::test]
async fn the_same_thing_changed_elsewhere_is_asked_about() {
    for world in World::all().await {
        let lena = world.put_lena();
        let mut bench = Bench::ready(world).await;
        bench.stop().await;
        bench.gives_job("Lena Fischer", "Director").await;
        bench.world.change_elsewhere(&lena, Elsewhere::Job);
        bench.start();
        bench.ends(ItemEnd::Question).await;
        let waiting = bench.waiting().await;
        let problem = waiting[0].problem.as_deref().unwrap();
        let fields = fields_changed_elsewhere(problem).unwrap();
        assert_eq!(fields, [ContactField::JobTitle], "{}", bench.world.name);
        assert!(job_at(&bench.world, &lena, NEW_JOB), "{}", bench.world.name);
        // "Keep theirs".
        assert!(bench.store.let_item_change_go(waiting[0].id).await.unwrap());
        assert_eq!(
            bench.open("Lena Fischer").await.record.card.job_title,
            NEW_JOB
        );
    }
}

#[tokio::test]
async fn what_waits_offline_goes_out_with_the_network() {
    for world in World::all().await {
        let lena = world.put_lena();
        let mut bench = Bench::ready(world).await;
        let is_offline = |notice: &ContactNotice| matches!(notice, ContactNotice::Status(status) if matches!(status.activity, Activity::Offline { .. }));
        bench.network.send(Connectivity::Offline).unwrap();
        bench.hears("offline", is_offline).await;
        let writes = bench.world.writes();
        bench.gives_job("Lena Fischer", "Director").await;
        let is_waiting = |notice: &ContactNotice| matches!(notice, ContactNotice::Status(status) if status.waiting == 1);
        bench.hears("change that waits", is_waiting).await;
        assert_eq!(bench.world.writes(), writes, "{}", bench.world.name);
        bench.network.send(Connectivity::Online).unwrap();
        bench.ends(ItemEnd::Over).await;
        assert!(
            job_at(&bench.world, &lena, "Director"),
            "{}",
            bench.world.name
        );
    }
}

#[tokio::test]
async fn an_account_that_is_switched_off_only_sends_what_waited() {
    for world in World::all().await {
        let lena = world.put_lena();
        let mut bench = Bench::ready(world).await;
        bench.stop().await;
        bench.gives_job("Lena Fischer", "Director").await;
        bench.world.put_sam();
        bench.is_shown = false;
        bench.start();
        bench.ends(ItemEnd::Over).await;
        assert!(
            job_at(&bench.world, &lena, "Director"),
            "{}",
            bench.world.name
        );
        bench.engine().refresh();
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(
            bench.names().await,
            ["Lena Fischer"],
            "{}",
            bench.world.name
        );
        // Switched on again, everything is read.
        bench.engine().show(true);
        let is_so = async |bench: &Bench| bench.names().await.len() == 2;
        bench.until("read again", is_so).await;
    }
}

// ----- What goes wrong between the engine and its server -----

/// The answer to any of its requests is lost, or the request is, and then my-mail is closed. After the start the change is asked for as one
/// that may have been done.
async fn cut_off(which: usize, after: usize, mishap: Mishap, is_new: bool) {
    let mut bench = Bench::gated(which).await;
    let lena = bench.world.put_lena();
    bench.start();
    bench.is_current().await;
    bench.stop().await;
    let name = format!("{} {after} {mishap:?} {is_new}", bench.world.name);
    if is_new {
        bench.does(mia(), None).await;
    } else {
        bench.gives_job("Lena Fischer", "Director").await;
    }
    // Google shows what was made only after a while, and until then it isn't asked for again: it was asked long ago.
    bench.ahead.store(-11 * 60_000, Ordering::SeqCst);
    // The first requests are the change's own.
    bench.cut_after(after, mishap);
    bench.start();
    let is_so = async |bench: &Bench| {
        let waiting = bench.waiting().await;
        waiting
            .first()
            .is_none_or(|one| one.state == ItemState::Asked || one.problem.is_some())
    };
    bench.until("asked for", is_so).await;
    bench.stop().await;
    bench.recover();
    bench.ahead.store(0, Ordering::SeqCst);
    bench.start();
    bench.is_all_sent().await;
    assert_eq!(bench.world.count(), if is_new { 2 } else { 1 }, "{name}");
    if is_new {
        assert_eq!(
            bench.names().await,
            ["Lena Fischer", "Mia Keller"],
            "{name}"
        );
    } else {
        assert!(job_at(&bench.world, &lena, "Director"), "{name}");
        assert!(bench.world.spouse(&lena), "{name}");
    }
    bench.stop().await;
}

#[tokio::test]
async fn a_change_cut_off_by_a_stop_is_made_once() {
    for which in 0..4 {
        for after in 0..3 {
            for mishap in [Mishap::LostAnswer, Mishap::Refused] {
                for is_new in [true, false] {
                    cut_off(which, after, mishap, is_new).await;
                }
            }
        }
    }
}

/// Its request is still on its way when my-mail ends, and arrives after all.
#[tokio::test]
async fn a_change_on_its_way_at_the_end_is_made_once() {
    for which in 0..2 {
        let mut bench = Bench::gated(which).await;
        bench.start();
        bench.is_current().await;
        bench.hold(true);
        bench.does(mia(), None).await;
        bench.is_asked().await;
        bench.stop().await;
        assert_eq!(bench.waiting().await[0].state, ItemState::Asked);
        bench.hold(false);
        bench.start();
        bench.is_all_sent().await;
        assert_eq!(bench.world.count(), 1, "{}", bench.world.name);
        assert_eq!(bench.names().await, ["Mia Keller"]);
    }
}

/// It is stopped, or the network comes back, while a change is on its way: the answer is waited for, and the change is not asked for twice.
#[tokio::test]
async fn a_change_on_its_way_is_not_given_up() {
    for is_stopped in [true, false] {
        for which in 0..2 {
            let mut bench = Bench::gated(which).await;
            bench.config.stop_within = PATIENCE;
            bench.start();
            bench.is_current().await;
            bench.hold(true);
            bench.does(mia(), None).await;
            bench.is_asked().await;
            let later = Duration::from_millis(200);
            if is_stopped {
                let engine = bench.engine.take().unwrap();
                tokio::join!(engine.stop(), async {
                    tokio::time::sleep(later).await;
                    bench.hold(false);
                });
            } else {
                bench.network.send_replace(Connectivity::Offline);
                tokio::time::sleep(later).await;
                bench.network.send_replace(Connectivity::Online);
                tokio::time::sleep(later).await;
                bench.hold(false);
                bench.ends(ItemEnd::Over).await;
                bench.stop().await;
            }
            assert_eq!(bench.waiting().await, [], "stopped: {is_stopped}");
            assert_eq!(bench.world.count(), 1);
            assert_eq!(bench.world.writes(), 1, "{}", bench.world.name);
        }
    }
}

/// It is stopped after it looked for what to ask, and before it asked: nothing goes out any more.
#[tokio::test]
async fn nothing_new_is_asked_once_it_is_stopped() {
    for world in World::all().await {
        let lena = world.put_lena();
        let mut bench = Bench::ready(world).await;
        bench.config.stop_within = PATIENCE;
        bench.stop().await;
        bench.start();
        bench.is_current().await;
        bench.gives_job("Lena Fischer", "Director").await;
        bench.ends(ItemEnd::Over).await;
        let writes = bench.world.writes();
        // The next change is stored, and then nobody can write: what looks for it waits.
        let from = bench.open("Lena Fischer").await;
        let engine = bench.engine.take().unwrap();
        bench
            .does(ContactWork::Delete { id: lena }, Some(&from))
            .await;
        let holder = bench.database();
        holder.execute_batch("BEGIN IMMEDIATE").unwrap();
        engine.changed();
        // It has begun to look by then.
        tokio::time::sleep(Duration::from_millis(200)).await;
        tokio::join!(engine.stop(), async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            holder.execute_batch("COMMIT").unwrap();
        });
        assert_eq!(bench.world.writes(), writes, "{}", bench.world.name);
        assert_ne!(bench.waiting().await[0].state, ItemState::Asked);
        assert_eq!(bench.world.count(), 1);
    }
}

/// When the outcome cannot be stored, it is kept until it can be: nothing is asked again, and nothing after it.
#[tokio::test]
async fn an_outcome_that_cannot_be_stored_is_not_lost() {
    for world in World::all().await {
        let lena = world.put_lena();
        let mut bench = Bench::ready(world).await;
        bench.sql(
            "CREATE TRIGGER broken BEFORE DELETE ON item_changes BEGIN SELECT RAISE(ABORT, 'broken'); END;",
        );
        bench.does(mia(), None).await;
        bench.gives_job("Lena Fischer", "Director").await;
        let is_storage = |notice: &ContactNotice| {
            matches!(notice, ContactNotice::Status(status) if matches!(status.activity,
                Activity::Problem { kind: ProblemKind::Storage, .. }))
        };
        bench.hears("trouble with the store", is_storage).await;
        bench.hears("trouble with the store", is_storage).await;
        assert_eq!(bench.world.count(), 2, "{}", bench.world.name);
        assert!(!job_at(&bench.world, &lena, "Director"));
        let writes = bench.world.writes();
        bench.sql("DROP TRIGGER broken;");
        bench.ends(ItemEnd::Over).await;
        bench.ends(ItemEnd::Over).await;
        assert_eq!(bench.world.count(), 2, "{}", bench.world.name);
        assert!(job_at(&bench.world, &lena, "Director"));
        assert_eq!(bench.world.writes(), writes + 1, "{}", bench.world.name);
        assert_eq!(bench.waiting().await, []);
    }
}

/// A page and where the next one begins are stored together or not at all: after a stop in between, everything is there.
#[tokio::test]
async fn a_page_that_cannot_be_stored_is_read_again() {
    for world in World::all().await {
        let mut bench = Bench::ready(world).await;
        bench.sql(
            "CREATE TRIGGER broken BEFORE INSERT ON contact_texts BEGIN SELECT RAISE(ABORT, 'broken'); END;",
        );
        bench.world.put_lena();
        bench.engine().refresh();
        let is_storage = |notice: &ContactNotice| {
            matches!(notice, ContactNotice::Status(status) if matches!(status.activity,
                Activity::Problem { kind: ProblemKind::Storage, .. }))
        };
        bench.hears("trouble with the store", is_storage).await;
        bench.stop().await;
        assert_eq!(bench.names().await, Vec::<String>::new());
        bench.sql("DROP TRIGGER broken;");
        bench.start();
        let is_so = async |bench: &Bench| bench.names().await == ["Lena Fischer"];
        bench.until("read", is_so).await;
    }
}

// ----- Two accounts in one store -----

/// The same person in two accounts: each change goes to its own server alone.
#[tokio::test]
async fn two_accounts_change_each_its_own() {
    let mut worlds = World::all().await.into_iter();
    while let (Some(first), Some(second)) = (worlds.next(), worlds.next()) {
        let (one, other) = (first.put_lena(), second.put_lena());
        let mut first = Bench::new(first).await;
        let mut second = first.beside(second).await;
        first.start();
        second.start();
        first.is_current().await;
        second.is_current().await;
        let rows = first
            .store
            .contact_list(ContactsOf::All, ContactOrder::FirstName, 0, 9);
        let rows = rows.await.unwrap();
        assert_eq!(rows.len(), 1, "one row for both");
        let parts = first.store.open_person(rows[0].contact).await.unwrap();
        assert_eq!(parts.len(), 2);
        let theirs = parts.iter().find(|part| part.account == second.account);
        second.does(ContactWork::Delete { id: other }, theirs).await;
        first.engine().changed();
        second.ends(ItemEnd::Over).await;
        assert_eq!((first.world.count(), second.world.count()), (1, 0));
        assert!(job_at(&first.world, &one, "Designer"));
        assert_eq!(first.names().await, ["Lena Fischer"]);
        first.stop().await;
        second.stop().await;
    }
}

/// What another account wants, or has to read, is nothing of this one's, and does not stand before it either.
#[tokio::test]
async fn another_accounts_work_is_left_alone() {
    let mut worlds = World::all().await.into_iter();
    while let (Some(first), Some(second)) = (worlds.next(), worlds.next()) {
        // Another account's comes first, as it is older.
        first.put_sam();
        let lena = second.put_lena();
        let mut first = Bench::ready(first).await;
        first.stop().await;
        let mut second = first.beside(second).await;
        second.start();
        second.is_current().await;
        second.stop().await;
        first.gives_job("Sam Weber", "Baker").await;
        second.gives_job("Lena Fischer", "Director").await;
        first.sql("UPDATE contacts SET to_read = 1;");
        let writes = first.world.writes();
        second.start();
        second.ends(ItemEnd::Over).await;
        assert!(job_at(&second.world, &lena, "Director"));
        let account = first.account;
        let is_so = async |bench: &Bench| {
            let left = bench.store.contacts_to_read(Timestamp::now(), 99).await;
            let left = left.unwrap();
            left.iter().all(|one| one.account == account)
        };
        second.until("read", is_so).await;
        // It has nothing to do any more, and looks a few times.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let waiting = first.waiting().await;
        assert_eq!(waiting.len(), 1);
        assert_eq!(
            (waiting[0].state, waiting[0].problem.as_deref()),
            (ItemState::Ready, None)
        );
        let left = first.store.contacts_to_read(Timestamp::now(), 99).await;
        assert_eq!(left.unwrap().len(), 1);
        assert_eq!(first.names().await, ["Lena Fischer", "Sam Weber"]);
        assert_eq!(first.world.writes(), writes);
        second.stop().await;
        // Nor does it say that something of its own waits.
        let mut last = None;
        while let Ok((_, notice)) = second.notices.try_recv() {
            if let ContactNotice::Status(status) = notice {
                last = Some(status.waiting);
            }
        }
        assert_eq!(last, Some(0));
    }
}

/// Of an account that is switched off nothing is read but what a change needs that still has to go out.
#[tokio::test]
async fn a_switched_off_account_reads_nobody_else() {
    for world in World::all().await {
        let lena = world.put_lena();
        world.put_sam();
        let mut bench = Bench::ready(world).await;
        bench.stop().await;
        bench.gives_job("Lena Fischer", "Director").await;
        bench.sql("UPDATE contacts SET to_read = 1;");
        bench.is_shown = false;
        bench.start();
        bench.is_all_sent().await;
        assert!(job_at(&bench.world, &lena, "Director"));
        // It has nothing to do any more, and looks a few times.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let left = bench.store.contacts_to_read(Timestamp::now(), 99).await;
        let left: Vec<_> = left.unwrap().into_iter().map(|one| one.id).collect();
        assert!(!left.is_empty() && !left.contains(&lena), "{left:?}");
    }
}

// ----- What others did meanwhile -----

/// Two of the user's own wait, and somebody else writes what the second is about.
#[tokio::test]
async fn the_second_of_two_is_asked_about() {
    for world in World::all().await {
        let lena = world.put_lena();
        let mut bench = Bench::ready(world).await;
        bench.stop().await;
        let from = bench.open("Lena Fischer").await;
        let wish = ContactWish {
            notes: Some("mine".to_owned()),
            ..ContactWish::default()
        };
        let work = ContactWork::Change {
            id: lena.clone(),
            wish: Box::new(wish),
        };
        bench.does(work, Some(&from)).await;
        bench.gives_job("Lena Fischer", "Director").await;
        bench.world.change_elsewhere(&lena, Elsewhere::Job);
        bench.start();
        let item = bench.stopped().await;
        assert_eq!(item.state, ItemState::Question, "{}", bench.world.name);
        assert!(job_at(&bench.world, &lena, NEW_JOB), "{}", bench.world.name);
        assert!(bench.world.spouse(&lena), "{}", bench.world.name);
    }
}

/// Another field was changed there: both stay, and so does what my-mail doesn't show.
#[tokio::test]
async fn two_computers_change_two_fields() {
    for world in World::all().await {
        let lena = world.put_lena();
        let mut bench = Bench::ready(world).await;
        bench.stop().await;
        bench.gives_job("Lena Fischer", "Director").await;
        bench.world.change_elsewhere(&lena, Elsewhere::Mobile);
        bench.start();
        bench.ends(ItemEnd::Over).await;
        let name = bench.world.name;
        assert!(job_at(&bench.world, &lena, "Director"), "{name}");
        assert!(job_at(&bench.world, &lena, "Example Ltd") || name == "Microsoft");
        let card = bench.open("Lena Fischer").await.record.card;
        assert_eq!(card.phones[0].number, NEW_MOBILE, "{name}");
        assert!(bench.world.spouse(&lena), "{name}");
    }
}

#[tokio::test]
async fn deleted_on_one_side_and_changed_on_the_other() {
    for world in World::all().await {
        let lena = world.put_lena();
        let mut bench = Bench::ready(world).await;
        bench.stop().await;
        // Changed here, deleted there: it is said, and what was typed is still to be seen.
        bench.gives_job("Lena Fischer", "Director").await;
        bench.world.delete_elsewhere(&lena);
        bench.start();
        let item = bench.stopped().await;
        assert_eq!(item.state, ItemState::Failed, "{}", bench.world.name);
        let row = bench.store.contact_row(item.contact.unwrap()).await;
        assert_eq!(row.unwrap().unwrap().name, "Lena Fischer");
        assert_eq!(bench.world.count(), 0, "{}", bench.world.name);
    }
    for world in World::all().await {
        let lena = world.put_lena();
        let mut bench = Bench::ready(world).await;
        bench.stop().await;
        // Deleted here, changed there: nothing goes that the user hasn't seen.
        let from = bench.open("Lena Fischer").await;
        bench
            .does(ContactWork::Delete { id: lena.clone() }, Some(&from))
            .await;
        bench.world.change_elsewhere(&lena, Elsewhere::Job);
        bench.start();
        let item = bench.stopped().await;
        assert_eq!(item.state, ItemState::Question, "{}", bench.world.name);
        assert_eq!(bench.world.count(), 1, "{}", bench.world.name);
    }
}

/// What becomes of one change can stop another one in the store. The user hears of that too, and once.
#[tokio::test]
async fn what_stops_without_being_asked_for_is_told_too() {
    for world in World::all().await {
        world.put_lena();
        let mut bench = Bench::ready(world).await;
        let from = bench.open("Lena Fischer").await;
        let change = NewItemChange {
            account: bench.account,
            call: ItemCall::Contact(ContactCall {
                place: bench.world.place.clone(),
                work: ContactWork::Delete {
                    id: from.record.id.clone(),
                },
                at: Timestamp::now(),
            }),
            kept: from.kept.clone(),
        };
        let in_an_hour = Timestamp::from_unix_millis(Timestamp::now().unix_millis() + 3_600_000);
        let added = bench
            .store
            .add_item_changes(vec![change], Some(in_an_hour))
            .await;
        assert!(matches!(added.unwrap(), ItemsAdded::Step(_)));
        bench.sql("UPDATE item_changes SET state = 'question', problem = 'changed_elsewhere'");
        bench.engine().changed();
        bench.ends(ItemEnd::Question).await;
        // What stopped before is known, also at the next start.
        bench.heard.clear();
        bench.engine().changed();
        bench.stop().await;
        bench.start();
        bench.is_current().await;
        let is_end = |notice: &ContactNotice| matches!(notice, ContactNotice::Change { .. });
        assert!(!bench.heard.iter().any(is_end), "{}", bench.world.name);
        assert_eq!(bench.world.count(), 1, "{}", bench.world.name);
    }
}

/// The answer or the request is lost, my-mail ends, somebody else writes the same field, and only after the next start it is asked again.
#[tokio::test]
async fn a_change_tried_again_after_a_start_writes_over_nobody() {
    for mishap in [Mishap::LostAnswer, Mishap::Refused] {
        for world in World::all().await {
            let lena = world.put_lena();
            let mut bench = Bench::ready(world).await;
            bench.stop().await;
            let quick = bench.config;
            bench.config.backoff = Backoff {
                first: Duration::from_hours(1),
                longest: Duration::from_hours(1),
            };
            bench.config.offline_backoff = bench.config.backoff;
            bench.start();
            bench.world.next_write(mishap);
            bench.gives_job("Lena Fischer", "Director").await;
            let is_so = async |bench: &Bench| {
                let waiting = bench.waiting().await;
                waiting
                    .iter()
                    .all(|one| one.state == ItemState::Ready && one.retry_at.is_some())
            };
            bench.until("put off", is_so).await;
            bench.stop().await;
            let is_left = !bench.waiting().await.is_empty();
            if let Fake::Dav(fake) = &bench.world.fake {
                let text = fake.text("people", "lena.vcf").unwrap();
                let text = text.replace("TITLE:Director", "TITLE:Designer");
                fake.put("people", "lena.vcf", text);
            }
            bench.world.change_elsewhere(&lena, Elsewhere::Job);
            bench.config = quick;
            bench.ahead.store(3 * 3_600_000, Ordering::SeqCst);
            bench.start();
            if is_left {
                let item = bench.stopped().await;
                assert_eq!(item.state, ItemState::Question, "{}", bench.world.name);
            }
            let name = bench.world.name;
            assert!(job_at(&bench.world, &lena, NEW_JOB), "{mishap:?} {name}");
        }
    }
}

// ----- Texts, pictures, ids, groups -----

const PICTURE: &str = "aGVsbG8gcGljdHVyZQ";

/// Lena with a text that is too large for the database, and a picture where the text has it.
fn put_large_lena(world: &World) -> RemoteId {
    let lena = world.put_lena();
    // No server's notes are longer than this, and it is two bytes for each.
    let large = "\u{fc}".repeat(1 << 19);
    match &world.fake {
        Fake::Microsoft(fake) => {
            let notes = serde_json::json!({"personalNotes": large});
            let mut mailbox = fake.mailbox();
            mailbox.contacts().change_elsewhere(lena.as_str(), &notes);
        }
        Fake::Google(fake) => {
            let more = serde_json::json!({
                "biographies": [{"value": large, "contentType": "TEXT_PLAIN"}],
                "photos": [{"url": format!("https://example.com/{PICTURE}")}],
            });
            fake.put_person(lena.as_str(), &more);
        }
        Fake::Dav(fake) => {
            let text = fake.text("people", "lena.vcf").unwrap();
            let picture =
                format!("PHOTO;ENCODING=b;TYPE=JPEG:{PICTURE}\r\nX-LARGE:{large}\r\nEND:VCARD");
            fake.put("people", "lena.vcf", text.replace("END:VCARD", &picture));
        }
    }
    lena
}

fn has_picture(world: &World, id: &RemoteId) -> bool {
    match &world.fake {
        // It is no part of what a contact says there.
        Fake::Microsoft(_) => true,
        Fake::Google(fake) => fake.person(id.as_str()).unwrap()["photos"]
            .to_string()
            .contains(PICTURE),
        Fake::Dav(fake) => fake.text("people", "lena.vcf").unwrap().contains(PICTURE),
    }
}

/// A picture and whatever else is large stays as it is, also when the change is sent after a start.
#[tokio::test]
async fn a_picture_survives_a_change_and_a_start() {
    for world in World::all().await {
        let lena = put_large_lena(&world);
        let mut bench = Bench::ready(world).await;
        for job in ["Director", "Partner"] {
            bench.stop().await;
            bench.gives_job("Lena Fischer", job).await;
            bench.world.next_write(Mishap::LostAnswer);
            bench.start();
            bench.is_all_sent().await;
            assert!(job_at(&bench.world, &lena, job), "{}", bench.world.name);
            assert!(has_picture(&bench.world, &lena), "{}", bench.world.name);
            assert!(bench.world.spouse(&lena), "{}", bench.world.name);
        }
    }
}

/// The text a change goes with is broken on the disk: it is read again, also in an account that is switched off, and the change goes out, or
/// the user is asked when somebody changed the contact meanwhile.
#[tokio::test]
async fn a_broken_text_holds_no_change_for_ever() {
    for is_shown in [true, false] {
        for is_changed in [false, true] {
            for world in World::all().await {
                let lena = put_large_lena(&world);
                let mut bench = Bench::ready(world).await;
                bench.stop().await;
                bench.gives_job("Lena Fischer", "Director").await;
                bench.break_files();
                bench.world.put_sam();
                if is_changed {
                    bench.world.change_elsewhere(&lena, Elsewhere::Job);
                }
                bench.is_shown = is_shown;
                bench.start();
                let name = format!("{} {is_shown} {is_changed}", bench.world.name);
                if is_changed {
                    let item = bench.stopped().await;
                    assert_eq!(item.state, ItemState::Question, "{name}");
                    let fields = fields_changed_elsewhere(item.problem.as_deref().unwrap());
                    assert_eq!(fields.unwrap(), [ContactField::JobTitle], "{name}");
                    assert!(job_at(&bench.world, &lena, NEW_JOB), "{name}");
                } else {
                    bench.is_all_sent().await;
                    assert!(job_at(&bench.world, &lena, "Director"), "{name}");
                }
                assert!(has_picture(&bench.world, &lena), "{name}");
                if !is_shown {
                    assert_eq!(bench.names().await, ["Lena Fischer"], "{name}");
                }
            }
        }
    }
}

/// Google gives a contact another id while a change of it waits: it is the same contact, and the change goes to it.
#[tokio::test]
async fn a_change_follows_a_contact_that_was_renumbered() {
    let world = World::google().await;
    let lena = world.put_lena();
    let mut bench = Bench::ready(world).await;
    let before = bench.open("Lena Fischer").await.id;
    bench.stop().await;
    bench.gives_job("Lena Fischer", "Director").await;
    let other = renumber(&bench.world, &lena);
    bench.start();
    bench.is_current().await;
    bench.is_all_sent().await;
    assert!(job_at(&bench.world, &other, "Director"));
    assert_eq!(bench.world.count(), 1);
    let after = bench.open("Lena Fischer").await;
    assert_eq!((after.id, after.record.id), (before, other));
}

/// A group is made with somebody in it, renamed, left and deleted, each of it with a lost answer and a start in between.
#[tokio::test]
async fn groups_follow_the_user() {
    for world in World::all().await {
        world.put_lena();
        let mut bench = Bench::ready(world).await;
        let name = bench.world.name;
        let lena = bench.open("Lena Fischer").await.record;
        let lena = Member {
            place: bench.world.place.clone(),
            id: lena.id,
            uid: lena.uid,
        };
        let are_names = matches!(bench.world.fake, Fake::Microsoft(_));
        let made = if are_names {
            ContactWork::ChangeMembers {
                group: GroupKey::Name("Climbing".to_owned()),
                join: vec![lena.clone()],
                leave: Vec::new(),
            }
        } else {
            ContactWork::CreateGroup {
                key: NewItemKey::random(Timestamp::now()),
                name: "Climbing".to_owned(),
                members: vec![lena.clone()],
            }
        };
        let own = async |bench: &Bench, wanted: &str| {
            let groups = bench.store.contact_groups().await.unwrap();
            let group = groups.into_iter().find(|one| one.name == wanted)?;
            bench.store.open_contact_group(group.id).await.unwrap()
        };
        let goes_out = async |bench: &mut Bench, work: ContactWork| {
            bench.stop().await;
            bench.world.next_write(Mishap::LostAnswer);
            bench.does(work, None).await;
            bench.start();
            bench.is_all_sent().await;
            bench.engine().refresh();
            bench.is_current().await;
        };
        goes_out(&mut bench, made).await;
        let group = own(&bench, "Climbing").await.expect(name);
        assert_eq!(group.members.len(), 1, "{name}");
        let renamed = ContactWork::RenameGroup {
            group: group.key.clone(),
            from: "Climbing".to_owned(),
            to: "Bouldering".to_owned(),
            members: vec![lena.clone()],
        };
        goes_out(&mut bench, renamed).await;
        assert!(own(&bench, "Climbing").await.is_none(), "{name}");
        let group = own(&bench, "Bouldering").await.expect(name);
        assert_eq!(group.members.len(), 1, "{name}");
        let deleted = ContactWork::DeleteGroup {
            group: group.key.clone(),
            members: vec![lena],
        };
        goes_out(&mut bench, deleted).await;
        assert!(own(&bench, "Bouldering").await.is_none(), "{name}");
        assert_eq!(bench.names().await, ["Lena Fischer"], "{name}");
    }
}

/// What a server refuses for good is said, and holds up nothing else.
#[tokio::test]
async fn a_refused_change_fails_and_the_next_goes_out() {
    for world in World::all().await {
        let lena = world.put_lena();
        let bench = Bench::ready(world).await;
        for _ in 0..20 {
            bench.world.next_write(Mishap::Denied);
        }
        bench.gives_job("Lena Fischer", "Director").await;
        let item = bench.stopped().await;
        assert_eq!(item.state, ItemState::Failed, "{}", bench.world.name);
        assert!(!job_at(&bench.world, &lena, "Director"));
    }
}

/// Google gives Lena another id, and its list says so.
fn renumber(world: &World, lena: &RemoteId) -> RemoteId {
    let Fake::Google(fake) = &world.fake else {
        unreachable!()
    };
    let mut person = fake.person(lena.as_str()).unwrap();
    let there = person.as_object_mut().unwrap();
    there.retain(|name, _| !["resourceName", "etag", "metadata"].contains(&name.as_str()));
    let before = serde_json::json!({"previousResourceNames": [lena.as_str()]});
    there.insert("metadata".to_owned(), before);
    fake.put_person("people/cother", &person);
    fake.delete_person(lena.as_str());
    "people/cother".parse().unwrap()
}

/// A deletion that waits, or whose first request was lost, when Google gives the contact another id: it is gone under that one too, and doesn't
/// come back in silence.
#[tokio::test]
async fn a_deletion_follows_a_contact_that_was_renumbered() {
    for is_out in [false, true] {
        let world = World::google().await;
        let lena = world.put_lena();
        let mut bench = Bench::ready(world).await;
        let quick = bench.config;
        bench.stop().await;
        let from = bench.open("Lena Fischer").await;
        let work = ContactWork::Delete { id: lena.clone() };
        bench.does(work, Some(&from)).await;
        if is_out {
            let slow = Backoff {
                first: Duration::from_hours(1),
                longest: Duration::from_hours(1),
            };
            bench.config.backoff = slow;
            bench.config.offline_backoff = slow;
            bench.world.next_write(Mishap::Refused);
            bench.start();
            let is_so = async |bench: &Bench| {
                let waiting = bench.waiting().await;
                let is_put_off =
                    |one: &WaitingItem| one.state == ItemState::Ready && one.retry_at.is_some();
                waiting.iter().all(is_put_off)
            };
            bench.until("put off", is_so).await;
            bench.stop().await;
            assert_eq!(bench.waiting().await.len(), 1);
            bench.config = quick;
            bench.ahead.store(3 * 3_600_000, Ordering::SeqCst);
        }
        renumber(&bench.world, &lena);
        bench.start();
        bench.is_all_sent().await;
        assert_eq!(bench.world.count(), 0, "{is_out}");
        assert_eq!(bench.names().await, Vec::<String>::new());
    }
}

/// A card gets another address while something waits for it: it is found by its `UID`.
#[tokio::test]
async fn what_waits_follows_a_card_to_another_address() {
    for is_deletion in [false, true] {
        for which in [2, 3] {
            let world = World::all().await.remove(which);
            let lena = world.put_lena();
            let mut bench = Bench::ready(world).await;
            bench.stop().await;
            let from = bench.open("Lena Fischer").await;
            if is_deletion {
                let work = ContactWork::Delete { id: lena.clone() };
                bench.does(work, Some(&from)).await;
            } else {
                bench.gives_job("Lena Fischer", "Director").await;
            }
            let Fake::Dav(fake) = &bench.world.fake else {
                unreachable!()
            };
            let name = lena.as_str().rsplit('/').next().unwrap();
            let text = fake.text("people", name).unwrap();
            fake.remove("people", name);
            fake.put("people", "elsewhere.vcf", text);
            bench.start();
            bench.is_all_sent().await;
            bench.is_current().await;
            if is_deletion {
                assert_eq!(bench.world.count(), 0, "{}", bench.world.name);
                assert_eq!(bench.names().await, Vec::<String>::new());
            } else {
                let Fake::Dav(fake) = &bench.world.fake else {
                    unreachable!()
                };
                let text = fake.text("people", "elsewhere.vcf").unwrap();
                assert!(text.contains("Director"), "{}", bench.world.name);
                assert_eq!(bench.names().await, ["Lena Fischer"]);
                assert_eq!(bench.open("Lena Fischer").await.id, from.id);
            }
        }
    }
}

/// While nobody knows whether a contact was made, asking doesn't count as making: the time after which it is certain runs from the only request
/// that may have made it, or it would never be over.
#[tokio::test]
async fn asking_what_became_of_it_moves_no_time() {
    let world = World::google().await;
    let mut bench = Bench::ready(world).await;
    let quick = bench.config;
    bench.stop().await;
    let slow = Backoff {
        first: Duration::from_mins(1),
        longest: Duration::from_mins(1),
    };
    bench.config.backoff = slow;
    bench.config.offline_backoff = slow;
    bench.world.next_write(Mishap::Refused);
    bench.does(mia(), None).await;
    bench.start();
    let is_put_off = async |bench: &Bench| {
        let waiting = bench.waiting().await;
        waiting
            .iter()
            .any(|one| one.state == ItemState::Ready && one.retry_at.is_some())
    };
    bench.until("put off", is_put_off).await;
    bench.stop().await;
    let asked_at = |bench: &Bench| -> i64 {
        let database = bench.database();
        let sql = "SELECT max(at) FROM handed_out";
        database.query_row(sql, [], |row| row.get(0)).unwrap()
    };
    let first = asked_at(&bench);
    bench.config = quick;
    bench.ahead.store(2 * 60_000, Ordering::SeqCst);
    let now = Timestamp::now().unix_millis() + 2 * 60_000;
    bench.start();
    let waits_for_google = async |bench: &Bench| {
        let waiting = bench.waiting().await;
        let is_long = |at: Timestamp| at.unix_millis() > now + 5 * 60_000;
        waiting
            .iter()
            .any(|one| one.state == ItemState::Ready && one.retry_at.is_some_and(is_long))
    };
    bench.until("waiting for Google", waits_for_google).await;
    assert_eq!(asked_at(&bench), first);
    assert_eq!(bench.world.count(), 0);
}
