//! The engine at Gmail: one history for the whole mailbox, and labels in place of folders.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{ALL_PATIENCE, PATIENCE, Patience, in_time};
use my_mail_gmail::fake::{FakeGmail, Fault};
use my_mail_gmail::{GmailClient, GmailConfig, LabelId, MessageId, QuotaBudget, RetryPolicy};
use my_mail_model::{
    AccountId, CategoryName, FlagChange, FlagStatus, Folder, FolderRole, MailAction,
    MessageSummary, Place, Places, Timestamp,
};
use my_mail_provider::Client;
use my_mail_provider::gmail::{AnyTokens, GmailMailbox};
use my_mail_store::{Chosen, Store};
use my_mail_sync::{Activity, Connectivity, Engine, Notice, Parts};
use proptest::prelude::*;
use tokio::sync::{mpsc, watch};

/// The token source of the clients that carry one in their type.
type Nobody = Arc<common::fake::FakeTokens>;

/// What of a message is compared: its folder, subject, whether it was read and has a star, and its categories.
type Seen = (FolderRole, String, bool, bool, Vec<String>);

struct Bench {
    gmail: Arc<FakeGmail>,
    store: Store,
    account: AccountId,
    dir: tempfile::TempDir,
    engine: Option<Engine>,
    network: watch::Sender<Connectivity>,
    sender: mpsc::UnboundedSender<(AccountId, Notice)>,
    notices: mpsc::UnboundedReceiver<(AccountId, Notice)>,
}

impl Bench {
    async fn new() -> Self {
        Self::at(Arc::new(FakeGmail::start().await)).await
    }

    /// Another my-mail at the same mailbox.
    async fn at(gmail: Arc<FakeGmail>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        let account = common::account(&store, 1).await;
        let (sender, notices) = mpsc::unbounded_channel();
        Self {
            gmail,
            store,
            account,
            dir,
            engine: None,
            network: watch::Sender::new(Connectivity::Unknown),
            sender,
            notices,
        }
    }

    fn start(&mut self) {
        assert!(self.engine.is_none());
        let config = GmailConfig::default()
            .with_endpoint(self.gmail.endpoint())
            .with_timeouts(Duration::from_secs(5), Duration::from_secs(5))
            // Nobody waits for the next minute.
            .with_budget(QuotaBudget::new(u32::MAX, 0))
            .with_retry(RetryPolicy::new(
                2,
                Duration::from_millis(1),
                Duration::from_millis(5),
            ));
        let client = GmailClient::new(config, AnyTokens::new(self.gmail.tokens())).unwrap();
        let mailbox: Client<Nobody> = GmailMailbox::new(client).into();
        self.engine = Some(Engine::start(Parts {
            account: self.account,
            mailbox,
            store: self.store.clone(),
            network: self.network.subscribe(),
            notices: self.sender.clone(),
            opened: None,
            // The regular looks are an hour apart.
            config: common::on_demand(),
        }));
    }

    async fn stop(&mut self) {
        self.engine.take().unwrap().stop().await;
        while self.notices.try_recv().is_ok() {}
    }

    async fn activity(&mut self, wanted: impl Fn(&Activity) -> bool) {
        in_time(async {
            loop {
                let notice = tokio::time::timeout(PATIENCE, self.notices.recv()).await;
                if let Notice::Status(status) = notice.expect("a notice in time").unwrap().1
                    && wanted(&status.activity)
                {
                    return;
                }
            }
        })
        .await;
    }

    async fn up_to_date(&mut self) {
        self.activity(|activity| *activity == Activity::UpToDate)
            .await;
    }

    async fn refresh(&mut self) {
        self.engine.as_ref().unwrap().refresh();
        self.activity(|activity| *activity == Activity::Syncing)
            .await;
        self.up_to_date().await;
    }

    async fn folders(&self) -> Vec<Folder> {
        self.store.folders(self.account).await.unwrap()
    }

    async fn stored(&self) -> Vec<(FolderRole, MessageSummary)> {
        let mut all = Vec::new();
        for folder in self.folders().await {
            // That of snoozed messages can go while they are read.
            let messages = common::messages_if_there(&self.store, folder.id).await;
            let messages = messages.unwrap_or_default();
            all.extend(messages.into_iter().map(|message| (folder.role, message)));
        }
        all
    }

    async fn message(&self, id: &MessageId) -> (FolderRole, MessageSummary) {
        let all = self.stored().await.into_iter();
        let mut found = all.filter(|(_, message)| message.server_id.as_str() == id.as_str());
        found.next().expect("the message is stored")
    }

    /// Does it here and tells the engine.
    async fn act(&self, id: &MessageId, action: MailAction) {
        let (_, message) = self.message(id).await;
        let chosen = Chosen::Messages(vec![message.id]);
        self.store.act(chosen, action).await.unwrap();
        self.engine.as_ref().unwrap().changed();
    }

    /// Waits until Gmail has everything the user changed.
    async fn sent(&self) {
        let began = Instant::now();
        while self.store.waiting_steps().await.unwrap() > 0 {
            assert!(began.elapsed() < PATIENCE, "changes are still waiting");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// The same, while time passes quickly.
    async fn sent_in_the_end(&self) {
        let mut patience = Patience::new();
        while self.store.waiting_steps().await.unwrap() > 0 {
            let tries = self.gmail.asked().len();
            assert!(patience.lasts(tries), "changes are still waiting");
            self.time_passes();
            self.engine.as_ref().unwrap().changed();
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Whatever was put off, for half a minute or longer because Gmail failed at it, is due.
    fn time_passes(&self) {
        let database = rusqlite::Connection::open(self.dir.path().join("mail.db")).unwrap();
        database.busy_timeout(PATIENCE).unwrap();
        let sql = "UPDATE message_shadows SET retry_at = 0 * retry_at, held_until = 0 * held_until";
        database.execute(sql, []).unwrap();
    }

    /// Somebody else at the same mailbox.
    fn client(&self) -> GmailClient<my_mail_gmail::fake::FakeTokens> {
        let config = GmailConfig::default().with_endpoint(self.gmail.endpoint());
        GmailClient::new(config, self.gmail.tokens()).unwrap()
    }

    async fn label_names(&self) -> BTreeMap<String, String> {
        let client = self.client();
        let mut labels = client.labels().await;
        // It meets the faults that were meant for the engine, three for each time one was made.
        for _ in 0..200 {
            if labels.is_err() {
                labels = client.labels().await;
            }
        }
        let labels = labels.unwrap().into_iter();
        labels
            .filter(|label| !label.is_system)
            .map(|label| (label.id.as_str().to_owned(), label.name))
            .collect()
    }

    /// Asserts that the store holds what Gmail does, each message once and in the folder its labels say.
    async fn assert_same(&self) {
        let names = self.label_names().await;
        // The label of ours is known by its folder; another my-mail's is a label like the user's.
        let ours: Vec<String> = self
            .folders()
            .await
            .into_iter()
            .filter(|folder| folder.role == FolderRole::Regular)
            .map(|folder| folder.server_id.to_string())
            .collect();
        assert!(ours.len() <= 1, "one folder for snoozed messages");
        let there: BTreeMap<String, Seen> = self
            .gmail
            .messages()
            .into_iter()
            .map(|message| {
                let has = |label: &str| message.labels.contains(label);
                let places: Places = [
                    ("INBOX", Place::Inbox),
                    ("SENT", Place::Sent),
                    ("DRAFT", Place::Drafts),
                    ("SPAM", Place::Spam),
                    ("TRASH", Place::Bin),
                ]
                .into_iter()
                .filter_map(|(label, place)| has(label).then_some(place))
                .chain(
                    ours.iter()
                        .any(|label| has(label))
                        .then_some(Place::Snoozed),
                )
                .collect();
                let mut categories: Vec<String> = message
                    .labels
                    .iter()
                    .filter(|label| !ours.contains(label))
                    .filter_map(|label| names.get(label).cloned())
                    .collect();
                categories.sort();
                let raw = String::from_utf8(message.raw.clone()).unwrap();
                let subject = raw.lines().find_map(|line| line.strip_prefix("Subject: "));
                let seen = (
                    places.folder(),
                    subject.unwrap().to_owned(),
                    !has("UNREAD"),
                    has("STARRED"),
                    categories,
                );
                (message.id.as_str().to_owned(), seen)
            })
            .collect();
        let stored = self.stored().await;
        let count = stored.len();
        let here: BTreeMap<String, Seen> = stored
            .into_iter()
            .map(|(role, message)| {
                let mut categories: Vec<String> =
                    message.categories.iter().map(ToString::to_string).collect();
                categories.sort();
                let seen = (
                    role,
                    message.subject.to_string(),
                    message.read,
                    message.flag == FlagStatus::Flagged,
                    categories,
                );
                (message.server_id.to_string(), seen)
            })
            .collect();
        assert_eq!(here.len(), count, "a message is in one folder");
        assert_eq!(here, there);
    }
}

fn numbered(gmail: &FakeGmail, count: usize) -> Vec<MessageId> {
    (0..count)
        .map(|number| gmail.deliver_text("bob@example.com", &format!("Number {number}"), "Hello"))
        .collect()
}

#[tokio::test]
async fn the_whole_mailbox_comes_and_then_what_is_new() {
    let mut bench = Bench::new().await;
    let ids = numbered(&bench.gmail, 130);
    let trip = bench.gmail.add_label("Trip");
    bench
        .gmail
        .relabel(&ids[3], &["STARRED", trip.as_str()], &["INBOX", "UNREAD"]);
    bench.gmail.relabel(&ids[4], &["SPAM"], &["INBOX"]);
    bench.start();
    bench.up_to_date().await;
    bench.assert_same().await;
    let roles: Vec<FolderRole> = bench.folders().await.iter().map(|one| one.role).collect();
    assert_eq!(roles.len(), 6);
    assert_eq!(bench.message(&ids[3]).await.0, FolderRole::Archive);

    bench
        .gmail
        .relabel(&ids[5], &["TRASH", trip.as_str()], &["INBOX"]);
    bench.gmail.delete(&ids[6]);
    let new = bench
        .gmail
        .deliver_text("bob@example.com", "New", "Hello again");
    bench.refresh().await;
    bench.assert_same().await;
    assert_eq!(bench.message(&ids[5]).await.0, FolderRole::DeletedItems);
    assert_eq!(bench.message(&new).await.0, FolderRole::Inbox);

    // A new start goes on where the last one ended.
    bench.stop().await;
    bench.gmail.relabel(&ids[7], &["STARRED"], &[]);
    let _ = bench.gmail.take_asked();
    bench.start();
    bench.up_to_date().await;
    bench.assert_same().await;
    let asked = bench.gmail.asked();
    assert!(
        !asked.iter().any(|one| one.path.starts_with("messages?")),
        "nothing is listed again: {asked:?}"
    );
    bench.stop().await;
}

/// A large mailbox is read in the end, however short my-mail runs each time.
#[tokio::test]
async fn the_first_load_goes_on_with_every_start() {
    let mut bench = Bench::new().await;
    let ids = numbered(&bench.gmail, 600);
    let mut runs = 0;
    let mut before = 0;
    while before < 600 {
        bench.start();
        let began = Instant::now();
        while bench.stored().await.len() <= before {
            assert!(began.elapsed() < PATIENCE, "it stays at {before}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        bench.stop().await;
        before = bench.stored().await.len();
        runs += 1;
    }
    assert!(runs > 2, "it was interrupted");
    bench.gmail.relabel(&ids[0], &["STARRED"], &[]);
    bench.start();
    bench.up_to_date().await;
    bench.refresh().await;
    bench.assert_same().await;
    bench.stop().await;
}

/// While old mail is still coming in, new mail is told of as new: that is what a notification goes by.
#[tokio::test]
async fn new_mail_is_new_during_the_first_load() {
    let mut bench = Bench::new().await;
    numbered(&bench.gmail, 900);
    // The lists take their time.
    let slow = Fault::Slow(Duration::from_millis(400));
    bench.gmail.fail("GET messages?", 4, slow);
    bench.start();
    let began = Instant::now();
    let mut late = None;
    let (mut as_new, mut as_old, mut is_there) = (Vec::new(), 0, false);
    loop {
        assert!(began.elapsed() < ALL_PATIENCE, "it never ends");
        let notice = tokio::time::timeout(PATIENCE, bench.notices.recv()).await;
        let Notice::Messages(changes) = notice.expect("a notice in time").unwrap().1 else {
            continue;
        };
        if changes.in_full_pass {
            as_old += changes.added.len();
        } else {
            as_new.extend(changes.added);
        }
        if changes.completed {
            break;
        }
        if late.is_none() {
            // The newest are there: now one comes.
            let from = "bob@example.com";
            late = Some(bench.gmail.deliver_text(from, "Just now", "Hello"));
        } else if !is_there && !as_new.is_empty() {
            is_there = true;
            assert!(as_old < 900, "all the old mail came first");
        }
    }
    let (_, message) = bench.message(&late.unwrap()).await;
    assert_eq!(as_new, [message.id]);
    assert!(is_there);
    assert_eq!(as_old, 900);
    bench.stop().await;
}

#[tokio::test]
async fn what_the_user_does_reaches_gmail() {
    let mut bench = Bench::new().await;
    let ids = numbered(&bench.gmail, 5);
    let trip = bench.gmail.add_label("Trip");
    bench.gmail.relabel(&ids[4], &["SPAM"], &["INBOX"]);
    bench.start();
    bench.up_to_date().await;
    bench.act(&ids[0], MailAction::Read(true)).await;
    bench.act(&ids[0], MailAction::Archive).await;
    bench.act(&ids[1], MailAction::Delete).await;
    bench.act(&ids[2], MailAction::Flag(FlagChange::Set)).await;
    let categories = MailAction::Categories {
        add: vec![
            CategoryName::new("Trip").unwrap(),
            CategoryName::new("Family").unwrap(),
        ],
        remove: Vec::new(),
    };
    bench.act(&ids[3], categories).await;
    bench.act(&ids[4], MailAction::NotJunk).await;
    bench.sent().await;
    let labels = |id: &MessageId| -> Vec<String> {
        let message = bench.gmail.message(id).unwrap();
        message.labels.into_iter().collect()
    };
    assert_eq!(labels(&ids[0]), [""; 0]);
    assert_eq!(labels(&ids[1]), ["TRASH", "UNREAD"]);
    assert_eq!(labels(&ids[2]), ["INBOX", "STARRED", "UNREAD"]);
    assert!(labels(&ids[3]).contains(&trip.as_str().to_owned()));
    assert_eq!(labels(&ids[3]).len(), 4);
    assert_eq!(labels(&ids[4]), ["INBOX", "UNREAD"]);
    bench.refresh().await;
    bench.assert_same().await;
    assert_eq!(bench.store.take_failures().await.unwrap(), []);
    bench.stop().await;
}

/// The label for snoozed messages: the id, and what it is called at Gmail.
async fn snoozed_label(bench: &Bench) -> (String, String) {
    let folders = bench.folders().await;
    let folder = folders.iter().find(|one| one.role == FolderRole::Regular);
    let id = folder.expect("the folder is there").server_id.to_string();
    let name = bench.label_names().await.remove(&id).unwrap();
    (id, name)
}

/// The user has a label "Snoozed" of their own. Snoozing makes another one, waking takes it off again, also after a new start, and the user's stays as
/// it is all the time.
#[tokio::test]
async fn a_snoozed_message_waits_under_a_label_of_ours() {
    let mut bench = Bench::new().await;
    let ids = numbered(&bench.gmail, 4);
    let users = bench.gmail.add_label("Snoozed");
    bench.gmail.relabel(&ids[0], &[users.as_str()], &[]);
    bench.gmail.relabel(&ids[3], &[users.as_str()], &["INBOX"]);
    bench.start();
    bench.up_to_date().await;
    let labels = |bench: &Bench, id: &MessageId| -> Vec<String> {
        let message = bench.gmail.message(id).unwrap();
        message.labels.into_iter().collect()
    };
    let before = labels(&bench, &ids[3]);
    let now = Timestamp::now().unix_millis();
    let until = Timestamp::from_unix_millis(now + 86_400_000);
    for id in &ids[..2] {
        bench.act(id, MailAction::Snooze(until)).await;
    }
    bench.sent().await;
    let (ours, name) = snoozed_label(&bench).await;
    assert_eq!(name, "Snoozed (my-mail)");
    assert_eq!(
        labels(&bench, &ids[0]),
        [ours.clone(), users.as_str().to_owned(), "UNREAD".to_owned()]
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
    );
    assert_eq!(labels(&bench, &ids[1]), [ours.as_str(), "UNREAD"]);
    bench.stop().await;

    // The next start knows it by what is stored.
    bench.start();
    bench.up_to_date().await;
    bench.refresh().await;
    for id in &ids[..2] {
        let (role, message) = bench.message(id).await;
        assert_eq!(role, FolderRole::Regular);
        assert_eq!(message.snoozed_until, Some(until));
    }
    // The label of ours is no category, and the user's is.
    let of = |message: MessageSummary| message.categories.len();
    assert_eq!(of(bench.message(&ids[0]).await.1), 1);
    assert_eq!(of(bench.message(&ids[1]).await.1), 0);

    bench.store.wake(until).await.unwrap();
    bench.engine.as_ref().unwrap().changed();
    bench.sent().await;
    assert!(labels(&bench, &ids[0]).contains(&"INBOX".to_owned()));
    assert_eq!(labels(&bench, &ids[1]), ["INBOX", "UNREAD"]);
    assert_eq!(labels(&bench, &ids[3]), before);
    bench.refresh().await;
    bench.assert_same().await;
    assert_eq!(bench.store.take_failures().await.unwrap(), []);
    bench.stop().await;
}

/// Another device ends a snooze by taking the label off, or all of them by deleting the label. No message is lost here, and the next snooze makes a new one.
#[tokio::test]
async fn a_label_of_ours_that_goes_takes_no_message_with_it() {
    let mut bench = Bench::new().await;
    let ids = numbered(&bench.gmail, 3);
    bench.start();
    bench.up_to_date().await;
    let until = Timestamp::from_unix_millis(Timestamp::now().unix_millis() + 86_400_000);
    for id in &ids {
        bench.act(id, MailAction::Snooze(until)).await;
    }
    bench.sent().await;
    let (ours, name) = snoozed_label(&bench).await;
    assert_eq!(name, "Snoozed");
    bench.gmail.relabel(&ids[0], &["INBOX"], &[&ours]);
    bench.refresh().await;
    assert_eq!(bench.message(&ids[0]).await.0, FolderRole::Inbox);

    bench
        .client()
        .delete_label(&LabelId::new(&ours).unwrap())
        .await
        .unwrap();
    // While it is not known here, one more is to be put under it.
    bench.act(&ids[0], MailAction::Snooze(until)).await;
    bench.sent_in_the_end().await;
    for _ in 0..3 {
        bench.refresh().await;
    }
    bench.assert_same().await;
    // Nothing would wake them any more, so they are in the Inbox, at Gmail too.
    for id in &ids[1..] {
        let (role, message) = bench.message(id).await;
        assert_eq!((role, message.snoozed_until), (FolderRole::Inbox, None));
    }

    bench.act(&ids[1], MailAction::Snooze(until)).await;
    bench.sent().await;
    let (new, name) = snoozed_label(&bench).await;
    assert_ne!(new, ours);
    assert_eq!(name, "Snoozed");
    bench.stop().await;
}

/// Gmail keeps its history for about a week.
#[tokio::test]
async fn a_history_that_ended_loses_nothing() {
    let mut bench = Bench::new().await;
    let ids = numbered(&bench.gmail, 60);
    bench.start();
    bench.up_to_date().await;
    bench.stop().await;
    bench.gmail.relabel(&ids[0], &["STARRED"], &["UNREAD"]);
    bench.gmail.relabel(&ids[1], &[], &["INBOX"]);
    bench.gmail.delete(&ids[2]);
    bench
        .gmail
        .deliver_text("bob@example.com", "New", "Hello again");
    bench.gmail.expire_history();
    let before = bench.message(&ids[5]).await.1.id;
    bench.start();
    bench.up_to_date().await;
    bench.refresh().await;
    bench.assert_same().await;
    // They are the messages that were here, and not others in their place.
    assert_eq!(bench.message(&ids[5]).await.1.id, before);
    bench.stop().await;
}

#[tokio::test]
async fn one_message_gmail_fails_to_give_holds_nothing_up() {
    let mut bench = Bench::new().await;
    let ids = numbered(&bench.gmail, 3);
    bench.gmail.fail(
        &format!("GET messages/{}", ids[1].as_str()),
        usize::MAX,
        Fault::status(500, "backendError"),
    );
    bench.start();
    bench.up_to_date().await;
    let here = bench.stored().await;
    assert_eq!(here.len(), 2, "{here:?}");
    bench.stop().await;
}

#[tokio::test]
async fn a_busy_gmail_is_left_alone_until_it_says() {
    let mut bench = Bench::new().await;
    let ids = numbered(&bench.gmail, 3);
    bench.start();
    bench.up_to_date().await;
    bench.gmail.relabel(&ids[0], &["STARRED"], &[]);
    bench.gmail.fail("GET history", 1, Fault::throttled(1));
    let _ = bench.gmail.take_asked();
    let began = Instant::now();
    bench.refresh().await;
    assert!(began.elapsed() >= Duration::from_secs(1));
    let asked = bench.gmail.asked();
    let looks = asked.iter().filter(|one| one.path.starts_with("history"));
    // The one that was turned away is not among them.
    assert_eq!(looks.count(), 1, "{asked:?}");
    bench.assert_same().await;
    bench.stop().await;
}

/// The user's change was done and the answer lost: the message is asked about, and nothing is done twice or taken back.
#[tokio::test]
async fn a_lost_answer_is_asked_after() {
    let mut bench = Bench::new().await;
    let ids = numbered(&bench.gmail, 2);
    bench.start();
    bench.up_to_date().await;
    bench.gmail.fail("POST batch", 3, Fault::LostAnswer);
    bench.act(&ids[0], MailAction::Archive).await;
    bench.act(&ids[1], MailAction::Read(true)).await;
    bench.sent().await;
    bench.refresh().await;
    bench.assert_same().await;
    assert_eq!(bench.message(&ids[0]).await.0, FolderRole::Archive);
    assert!(bench.message(&ids[1]).await.1.read);
    bench.stop().await;
}

#[tokio::test]
async fn without_a_sign_in_it_asks_for_one() {
    let mut bench = Bench::new().await;
    numbered(&bench.gmail, 1);
    bench.start();
    bench.up_to_date().await;
    bench.gmail.end_sign_in();
    bench.engine.as_ref().unwrap().refresh();
    bench
        .activity(|activity| *activity == Activity::NeedsSignIn)
        .await;
    assert_eq!(bench.stored().await.len(), 1);
    bench.stop().await;
}

/// What happens to a mailbox. Numbers pick a message among those that are there.
#[derive(Debug, Clone)]
enum Event {
    Arrive(u8),
    Label(usize, u8, u8),
    Gone(usize),
    /// Somebody deletes a label, but for the one called "Trip".
    Unlabel(usize),
    /// The snoozed messages come back.
    Wake,
    /// The user does something here.
    Act(usize, u8),
    Forget,
    Fail(u8),
    Refresh,
    Restart,
    Settle,
}

const MARKS: [&str; 5] = ["INBOX", "UNREAD", "STARRED", "TRASH", "SPAM"];

fn some(bits: u8) -> Vec<&'static str> {
    let on = |bit: usize| bits & (1 << bit) != 0;
    let all = MARKS.into_iter().enumerate();
    all.filter_map(|(bit, label)| on(bit).then_some(label))
        .collect()
}

fn events() -> impl Strategy<Value = Vec<Event>> {
    let one = any::<usize>;
    let event = prop_oneof![
        3 => any::<u8>().prop_map(Event::Arrive),
        4 => (one(), any::<u8>(), any::<u8>()).prop_map(|(at, on, off)| Event::Label(at, on, off)),
        1 => one().prop_map(Event::Gone),
        5 => (one(), any::<u8>()).prop_map(|(at, what)| Event::Act(at, what)),
        1 => one().prop_map(Event::Unlabel),
        1 => Just(Event::Wake),
        1 => Just(Event::Forget),
        1 => any::<u8>().prop_map(Event::Fail),
        3 => Just(Event::Refresh),
        1 => Just(Event::Restart),
        2 => Just(Event::Settle),
    ];
    prop::collection::vec(event, 0..40)
}

fn tomorrow() -> Timestamp {
    Timestamp::from_unix_millis(Timestamp::now().unix_millis() + 86_400_000)
}

async fn happen(bench: &mut Bench, event: Event, trip: &LabelId, serial: &mut u32) {
    let ids: Vec<MessageId> = bench
        .gmail
        .messages()
        .into_iter()
        .map(|one| one.id)
        .collect();
    let of = |at: usize| ids.get(at.checked_rem(ids.len())?);
    match event {
        Event::Arrive(bits) => {
            *serial += 1;
            let raw = format!("From: bob@example.com\r\nSubject: Number {serial}\r\n\r\nHello\r\n");
            bench.gmail.deliver(raw.as_bytes(), &some(bits));
        }
        Event::Label(at, on, off) => {
            if let Some(id) = of(at) {
                let mut on = some(on);
                let mut off = some(off);
                match at % 3 {
                    0 => on.push(trip.as_str()),
                    1 => off.push(trip.as_str()),
                    _ => {}
                }
                off.retain(|label| !on.contains(label));
                bench.gmail.relabel(id, &on, &off);
            }
        }
        Event::Gone(at) => {
            if let Some(id) = of(at) {
                bench.gmail.delete(id);
            }
        }
        Event::Act(at, what) => {
            let stored = bench.stored().await;
            let Some(index) = at.checked_rem(stored.len()) else {
                return;
            };
            let trip = || vec![CategoryName::new("Trip").unwrap()];
            let action = match what % 11 {
                0 => MailAction::Read(true),
                1 => MailAction::Read(false),
                2 => MailAction::Flag(FlagChange::Set),
                3 => MailAction::Archive,
                4 => MailAction::Delete,
                5 => MailAction::Junk,
                6 => MailAction::NotJunk,
                7 => MailAction::Categories {
                    add: trip(),
                    remove: Vec::new(),
                },
                8 => MailAction::Categories {
                    add: Vec::new(),
                    remove: trip(),
                },
                _ => MailAction::Snooze(tomorrow()),
            };
            let chosen = Chosen::Messages(vec![stored[index].1.id]);
            // It may be gone since it was looked at, and then there is nothing to do it to.
            let _ = bench.store.act(chosen, action).await;
            bench.engine.as_ref().unwrap().changed();
        }
        Event::Unlabel(at) => {
            let names = bench.label_names().await;
            let mut others = names.into_keys().filter(|id| id != trip.as_str());
            if let Some(id) = others.nth(at % 3) {
                let id = LabelId::new(&id).unwrap();
                // It can be gone already.
                let _ = bench.client().delete_label(&id).await;
            }
        }
        Event::Wake => {
            bench.store.wake(tomorrow()).await.unwrap();
            bench.engine.as_ref().unwrap().changed();
        }
        Event::Forget => bench.gmail.expire_history(),
        Event::Fail(what) => {
            let (what, fault) = match what % 5 {
                0 => ("history", Fault::status(500, "backendError")),
                1 => ("POST batch", Fault::LostAnswer),
                2 => ("POST batch", Fault::LostRequest),
                3 => ("/modify", Fault::status(500, "backendError")),
                _ => ("GET labels", Fault::LostRequest),
            };
            bench.gmail.fail(what, 3, fault);
        }
        Event::Refresh => bench.engine.as_ref().unwrap().refresh(),
        Event::Restart => {
            bench.stop().await;
            bench.start();
        }
        Event::Settle => tokio::time::sleep(Duration::from_millis(30)).await,
    }
}

/// What happens, and at which of the my-mails.
async fn play(count: usize, events: Vec<(usize, Event)>) {
    let gmail = Arc::new(FakeGmail::start().await);
    let trip = gmail.add_label("Trip");
    let mut all = Vec::new();
    for _ in 0..count {
        let mut bench = Bench::at(Arc::clone(&gmail)).await;
        bench.start();
        all.push(bench);
    }
    let mut serial = 0;
    for (at, event) in events {
        happen(&mut all[at % count], event, &trip, &mut serial).await;
    }
    // Gmail recovers in the end, and by then what it failed at is due again.
    for bench in &all {
        let began = Instant::now();
        while bench.store.waiting_steps().await.unwrap() > 0 {
            assert!(began.elapsed() < PATIENCE, "changes are still waiting");
            bench.time_passes();
            bench.engine.as_ref().unwrap().changed();
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    for bench in &mut all {
        // One last look, by an engine with nothing left to do before.
        bench.stop().await;
        bench.start();
        bench.up_to_date().await;
        bench.refresh().await;
        bench.refresh().await;
        bench.assert_same().await;
        bench.stop().await;
    }
}

fn run(count: usize, events: Vec<(usize, Event)>) {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
        .block_on(play(count, events));
}

/// Each case is a whole mailbox and several engines, so there are fewer than elsewhere, unless `PROPTEST_CASES` asks for more.
fn config() -> ProptestConfig {
    let default = ProptestConfig::default();
    ProptestConfig {
        cases: if std::env::var_os("PROPTEST_CASES").is_some() {
            default.cases
        } else {
            32
        },
        max_shrink_iters: 200,
        ..default
    }
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn the_store_ends_up_like_gmail(events in events()) {
        run(1, events.into_iter().map(|event| (0, event)).collect());
    }

    /// Two my-mails at one mailbox, on two computers: both end up like it, and nothing goes round between them for ever.
    #[test]
    fn two_my_mails_end_up_alike(events in events(), at in prop::collection::vec(0..2_usize, 40)) {
        run(2, at.into_iter().zip(events).collect());
    }
}

/// Gmail is busy or away for much longer than a change that fails is tried: the user's change waits, and goes through in the end.
#[tokio::test]
async fn a_long_outage_ends_no_change() {
    for (status, reason) in [
        (429, "rateLimitExceeded"),
        (503, "backendError"),
        (504, "backendError"),
    ] {
        outlives(Fault::status(status, reason)).await;
    }
}

async fn outlives(trouble: Fault) {
    let mut bench = Bench::new().await;
    let ids = numbered(&bench.gmail, 2);
    bench.start();
    bench.up_to_date().await;
    // Nobody is answered: what strikes one of them only is that one's own trouble. Each time they are sent three times.
    bench.gmail.fail("/modify", 90, trouble);
    // One step, so that it ends for both in the same round.
    let both = bench.stored().await.into_iter().map(|(_, one)| one.id);
    let both = Chosen::Messages(both.collect());
    bench.store.act(both, MailAction::Read(true)).await.unwrap();
    bench.engine.as_ref().unwrap().changed();
    // The history comes meanwhile, so they wait by themselves for longer and longer.
    bench.sent_in_the_end().await;
    assert_eq!(bench.store.take_failures().await.unwrap(), []);
    for id in &ids {
        let labels = bench.gmail.message(id).unwrap().labels;
        assert_eq!(labels.into_iter().collect::<Vec<_>>(), ["INBOX"]);
    }
    bench.refresh().await;
    bench.assert_same().await;
    bench.stop().await;
}

/// Gmail has labels and no folders: a new one, at the top or not, is refused there and gone here again, and says why. Its archive is all mail, so
/// none is ever made.
#[tokio::test]
async fn a_folder_at_the_top_is_refused_and_an_archive_is_not_made() {
    let mut bench = Bench::new().await;
    let id = bench
        .gmail
        .deliver_text("bob@example.com", "Plans", "Hello");
    bench.start();
    bench.up_to_date().await;
    let before = bench.folders().await.len();
    let (folder, _) = bench
        .store
        .create_folder(bench.account, None, "Plans".to_owned(), None)
        .await
        .unwrap()
        .expect("its top is known");
    bench.engine.as_ref().unwrap().changed();
    bench.sent().await;
    let failures = bench.store.take_failures().await.unwrap();
    assert_eq!(failures.len(), 1);
    assert!(bench.store.folder(folder).await.unwrap().is_none());
    bench.act(&id, MailAction::Archive).await;
    bench.sent().await;
    assert_eq!(bench.message(&id).await.0, FolderRole::Archive);
    assert_eq!(bench.folders().await.len(), before);
    assert_eq!(bench.label_names().await.len(), 0);
    bench.store.undo(None).await.unwrap().unwrap();
    bench.engine.as_ref().unwrap().changed();
    bench.sent().await;
    assert_eq!(bench.message(&id).await.0, FolderRole::Inbox);
    assert_eq!(bench.store.take_failures().await.unwrap(), []);
    bench.stop().await;
}
