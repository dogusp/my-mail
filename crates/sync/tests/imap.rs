//! The engine at a mail server: what it does because the server says something by itself, and when a folder is numbered anew.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;
#[path = "../../imap/tests/common/mod.rs"]
mod server;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{PATIENCE, Patience, in_time};
use my_mail_model::{
    AccountId, Capabilities, CategoryName, FailureReason, Folder, FolderId, FolderRole, MailAction,
    MessageId, MessageSummary, ServerId, StepId, Timestamp,
};
use my_mail_provider::Client;
use my_mail_provider::imap::{AnyCredentials, ImapMailbox, MoveLog};
use my_mail_store::{Chosen, Store};
use my_mail_sync::{Activity, BegunMoves, Connectivity, Engine, Notice, Parts};
use server::{ALL_MAIL, BIN, EVERYTHING, Fake, PASSWORD, Passwords, SPAM, Trick, mail};
use tokio::sync::{mpsc, watch};

/// The token source of the clients that have one; a mail server has none.
type Nobody = Arc<common::fake::FakeTokens>;

struct Bench {
    fake: Fake,
    store: Store,
    account: AccountId,
    dir: tempfile::TempDir,
    engine: Option<Engine>,
    network: watch::Sender<Connectivity>,
    sender: mpsc::UnboundedSender<(AccountId, Notice)>,
    notices: mpsc::UnboundedReceiver<(AccountId, Notice)>,
}

impl Bench {
    async fn new(count: u32) -> Self {
        Self::at(Fake::with_mails(EVERYTHING, count)).await
    }

    async fn at(fake: Fake) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        let account = common::account(&store, 1).await;
        let (sender, notices) = mpsc::unbounded_channel();
        Self {
            fake,
            store,
            account,
            dir,
            engine: None,
            network: watch::Sender::new(Connectivity::Unknown),
            sender,
            notices,
        }
    }

    async fn start(&mut self) {
        let passwords = Arc::new(Passwords::new(&[PASSWORD]));
        let client = self.fake.client_with(AnyCredentials::new(passwords)).await;
        let mailbox: Client<Nobody> = ImapMailbox::new(client, Capabilities::IMAP)
            .with_move_log(BegunMoves::new(self.store.clone(), self.account))
            .into();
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
        self.up_to_date().await;
    }

    /// What the server's adapter calls a message.
    fn server_id(&self, message: MessageId) -> ServerId {
        let database = rusqlite::Connection::open(self.dir.path().join("mail.db")).unwrap();
        let sql = "SELECT server_id FROM messages WHERE id = ?1";
        let id: String = database
            .query_row(sql, [message.raw()], |row| row.get(0))
            .unwrap();
        id.parse().unwrap()
    }

    async fn stop(&mut self) {
        self.engine.take().unwrap().stop().await;
        while self.notices.try_recv().is_ok() {}
    }

    async fn up_to_date(&mut self) {
        in_time(async {
            loop {
                let notice = tokio::time::timeout(PATIENCE, self.notices.recv()).await;
                if let Notice::Status(status) = notice.expect("a notice in time").unwrap().1
                    && status.activity == Activity::UpToDate
                {
                    return;
                }
            }
        })
        .await;
    }

    async fn inbox(&self) -> FolderId {
        let folders = self.store.folders(self.account).await.unwrap();
        let inbox = folders.iter().find(|one| one.role == FolderRole::Inbox);
        inbox.unwrap().id
    }

    async fn messages(&self) -> Vec<MessageSummary> {
        common::messages(&self.store, self.inbox().await).await
    }

    /// Every message that is here, each with the folder it is shown in: its subject, and its categories.
    async fn everything(&self) -> Vec<(FolderRole, String, Vec<String>)> {
        let mut all = Vec::new();
        for folder in self.store.folders(self.account).await.unwrap() {
            // One of a label can go while they are read.
            let messages = common::messages_if_there(&self.store, folder.id).await;
            for message in messages.unwrap_or_default() {
                let names = message.categories.iter();
                let names = names.map(|name| name.as_str().to_owned()).collect();
                all.push((folder.role, message.subject.to_string(), names));
            }
        }
        all.sort_by(|one, other| one.1.cmp(&other.1));
        all
    }

    /// Waits until exactly these are here.
    async fn until_only(&self, wanted: &[(FolderRole, u32, &[&str])]) {
        let wanted: Vec<(FolderRole, String, Vec<String>)> = wanted
            .iter()
            .map(|(role, number, names)| {
                let names = names.iter().map(|&name| name.to_owned()).collect();
                (*role, format!("Number {number}"), names)
            })
            .collect();
        let began = Instant::now();
        loop {
            let there = self.everything().await;
            if there == wanted {
                return;
            }
            assert!(began.elapsed() < PATIENCE, "it stays at {there:?}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Waits until the Inbox holds what `wanted` says.
    async fn until(&self, wanted: impl Fn(&[MessageSummary]) -> bool) {
        let began = Instant::now();
        loop {
            let messages = self.messages().await;
            if wanted(&messages) {
                return;
            }
            assert!(began.elapsed() < PATIENCE, "it stays at {messages:?}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// How many messages the server has in the archive and in the bin.
    fn counts(&self) -> (usize, usize) {
        let count = |name: &str| self.fake.folder(name, |folder| folder.mails.len());
        (count("Archive"), count("Trash"))
    }

    /// Waits until everything the user did came to an end, without the pauses between the tries. How many failures there are to
    /// tell.
    async fn until_nothing_waits(&self) -> usize {
        let began = Instant::now();
        while self.store.waiting_steps().await.unwrap() > 0 {
            assert!(began.elapsed() < PATIENCE, "it still waits");
            self.time_passes();
            self.engine.as_ref().unwrap().changed();
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        self.store.take_failures().await.unwrap().len()
    }

    /// What was put off for some minutes is due.
    fn time_passes(&self) {
        let database = rusqlite::Connection::open(self.dir.path().join("mail.db")).unwrap();
        database.busy_timeout(PATIENCE).unwrap();
        for table in ["message_shadows", "message_deletions"] {
            let due =
                format!("UPDATE {table} SET retry_at = 0 * retry_at, held_until = 0 * held_until");
            database.execute(&due, []).unwrap();
        }
    }

    /// Nothing that waits is due for an hour, or before [`Self::time_passes`]. While my-mail is stopped.
    fn wait_long(&self) {
        let database = rusqlite::Connection::open(self.dir.path().join("mail.db")).unwrap();
        database
            .execute_batch(
                "UPDATE message_shadows SET retry_at = (unixepoch() + 3600) * 1000;
                 UPDATE message_deletions SET retry_at = (unixepoch() + 3600) * 1000;",
            )
            .unwrap();
    }

    /// Message `number` where the list of `folder` has it.
    async fn message_in(&self, folder: FolderId, number: u32) -> MessageId {
        let messages = common::messages(&self.store, folder).await;
        let subject = format!("Number {number}");
        let mut found = messages
            .iter()
            .filter(|one| one.subject.as_str() == subject);
        found.next().unwrap_or_else(|| panic!("no {subject}")).id
    }

    async fn delete_for_good(&self, message: MessageId) {
        let chosen = Chosen::Messages(vec![message]);
        let asked = self.store.act(chosen, MailAction::DeleteForever).await;
        let asked = asked.unwrap().ask.unwrap();
        self.store.delete_forever(asked).await.unwrap();
    }

    /// Waits until the server is listened to for the `times`th time.
    async fn listened(&self, times: usize) {
        let began = Instant::now();
        while self.fake.count("IDLE") < times {
            assert!(began.elapsed() < PATIENCE, "nobody listens");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

#[tokio::test]
async fn new_mail_is_here_when_the_server_says_so() {
    let mut bench = Bench::new(3).await;
    bench.start().await;
    assert_eq!(bench.messages().await.len(), 3);
    bench.listened(1).await;
    bench.fake.inbox(|inbox| inbox.add(&mail(4)));
    bench.fake.tell("* 4 EXISTS");
    bench.until(|messages| messages.len() == 4).await;
    // It is listened to again, after a pause of the network too.
    bench.listened(2).await;
    bench.network.send_replace(Connectivity::Offline);
    bench.network.send_replace(Connectivity::Online);
    bench.listened(3).await;
    bench.fake.inbox(|inbox| inbox.remove(1).unwrap());
    bench.fake.tell("* 1 EXPUNGE");
    bench.until(|messages| messages.len() == 3).await;
    bench.stop().await;
}

/// This server says nothing of conversations, so they come from the headers: also when the answer is read before what it answers, and again after
/// the messages went to another folder.
#[tokio::test]
async fn an_answer_is_with_what_it_answers() {
    let answer = |id: u32, headers: &str| {
        format!(
            "Message-ID: <m{id}@example.org>\r\n{headers}Subject: Re: Number 1\r\nFrom: Ada <ada@example.org>\r\n\
             Content-Type: text/plain\r\n\r\nHello\r\n"
        )
        .into_bytes()
    };
    let mut bench = Bench::new(2).await;
    let named = "References: <m1@example.org>\r\nIn-Reply-To: <m1@example.org>\r\n";
    bench.fake.inbox(|inbox| {
        inbox.add(&answer(3, named));
        inbox.add(&answer(4, "In-Reply-To: <m3@example.org>\r\n"))
    });
    bench.start().await;
    let talks = |messages: &[MessageSummary]| {
        let mut talks: Vec<_> = messages
            .iter()
            .map(|one| (one.server_id.clone(), one.conversation.clone()))
            .collect();
        talks.sort_by(|one, other| one.0.as_str().cmp(other.0.as_str()));
        talks
            .into_iter()
            .map(|(_, talk)| talk.unwrap())
            .collect::<Vec<_>>()
    };
    let messages = bench.messages().await;
    let before = talks(&messages);
    assert_eq!(before.len(), 4);
    assert!(
        before[0] == before[2] && before[2] == before[3],
        "{before:?}"
    );
    assert_ne!(before[0], before[1]);
    // What an answer to the last one names.
    let last = messages
        .iter()
        .find(|one| one.server_id.as_str().ends_with(".4"));
    let references = bench.store.references(last.unwrap().id).await.unwrap();
    assert_eq!(references.to_line(), "<m3@example.org>");

    let folders = bench.store.folders(bench.account).await.unwrap();
    let archive = folders.iter().find(|one| one.role == FolderRole::Archive);
    let archive = archive.unwrap().id;
    let chosen = Chosen::Messages(messages.iter().map(|one| one.id).collect());
    bench
        .store
        .act(chosen, MailAction::MoveTo(archive))
        .await
        .unwrap();
    assert_eq!(bench.until_nothing_waits().await, 0);
    let mut there = talks(&common::messages(&bench.store, archive).await);
    there.sort_by(|one, other| one.as_str().cmp(other.as_str()));
    let mut before = before;
    before.sort_by(|one, other| one.as_str().cmp(other.as_str()));
    assert_eq!(there, before);
    bench.stop().await;
}

/// Gmail with an app password: a message with several labels is one, a label is a category, and what the user does goes there.
#[tokio::test]
async fn at_gmail_a_mail_is_one_mail_with_its_labels() {
    let mut bench = Bench::at(Fake::labelled()).await;
    bench.fake.deliver(ALL_MAIL, 1, &["\\Inbox", "Travel"]);
    bench.fake.deliver(ALL_MAIL, 2, &["Travel"]);
    bench.start().await;
    let (inbox, archive) = (FolderRole::Inbox, FolderRole::Archive);
    let travel: &[&str] = &["Travel"];
    bench
        .until_only(&[(inbox, 1, travel), (archive, 2, travel)])
        .await;

    // Whatever comes into the mailbox is heard of, also what never was in the Inbox.
    bench.listened(1).await;
    bench.fake.deliver(ALL_MAIL, 3, &["Work/Plans"]);
    bench.fake.tell("* 3 EXISTS");
    let plans: &[&str] = &["Work/Plans"];
    let third = (archive, 3, plans);
    bench
        .until_only(&[(inbox, 1, travel), (archive, 2, travel), third])
        .await;

    let one = bench.messages().await.remove(0);
    let name = |name: &str| vec![CategoryName::new(name).unwrap()];
    let relabel = MailAction::Categories {
        add: name("Work/Plans"),
        remove: name("Travel"),
    };
    let folders = bench.store.folders(bench.account).await.unwrap();
    let id_of = |role: FolderRole| folders.iter().find(|one| one.role == role).unwrap().id;
    let at_gmail =
        |labels: &[&str]| -> Vec<String> { labels.iter().map(|&label| label.to_owned()).collect() };
    for (action, folder, labels) in [
        (relabel, ALL_MAIL, at_gmail(&["Work/Plans", "\\Inbox"])),
        (
            MailAction::MoveTo(id_of(archive)),
            ALL_MAIL,
            at_gmail(plans),
        ),
        (MailAction::Delete, BIN, at_gmail(plans)),
        (
            MailAction::MoveTo(id_of(inbox)),
            ALL_MAIL,
            at_gmail(&["Work/Plans", "\\Inbox"]),
        ),
    ] {
        let chosen = Chosen::Messages(vec![one.id]);
        bench.store.act(chosen, action).await.unwrap();
        assert_eq!(bench.until_nothing_waits().await, 0);
        let there: (String, Vec<String>) = bench.fake.whereabouts(1).unwrap();
        assert_eq!(there, (folder.to_owned(), labels));
        assert_eq!(bench.fake.count_at_gmail(), 3);
    }
    bench.engine.as_ref().unwrap().refresh();
    bench.up_to_date().await;
    bench
        .until_only(&[(inbox, 1, plans), (archive, 2, travel), third])
        .await;
    // It is the same one all the way.
    assert_eq!(bench.messages().await[0].id, one.id);
    bench.stop().await;
}

/// Such an account was followed folder by folder before, or the user had hidden one of Gmail's folders from IMAP: then a message is there once for
/// every label. Afterwards it is one, and the folders of the labels are gone.
#[tokio::test]
async fn folders_turn_into_labels_and_no_mail_is_there_twice() {
    let mut bench = Bench::at(Fake::labelled()).await;
    bench.fake.deliver(ALL_MAIL, 1, &["\\Inbox", "Travel"]);
    bench.fake.deliver(ALL_MAIL, 2, &["Travel"]);
    let hidden = bench.fake.state().folders.remove(SPAM).unwrap();
    bench.start().await;
    let regular = FolderRole::Regular;
    let is_there = |all: &[(FolderRole, String, Vec<String>)], role: FolderRole| {
        let of_it = all.iter().filter(|(one, ..)| *one == role);
        of_it.count()
    };
    let before = bench.everything().await;
    assert_eq!(is_there(&before, regular), 2, "{before:?}");
    assert_eq!(is_there(&before, FolderRole::Inbox), 1);
    bench.stop().await;

    bench.fake.state().folders.insert(SPAM.to_owned(), hidden);
    bench.start().await;
    let travel: &[&str] = &["Travel"];
    let expected = [
        (FolderRole::Inbox, 1, travel),
        (FolderRole::Archive, 2, travel),
    ];
    bench.until_only(&expected).await;
    let folders = bench.store.folders(bench.account).await.unwrap();
    assert!(folders.iter().all(|folder| folder.role != regular));
    assert_eq!(folders.len(), 6);
    // And it stays so after a new start.
    bench.stop().await;
    bench.start().await;
    bench.until_only(&expected).await;
    bench.stop().await;
}

/// What the user did in a label's folder waits, and the folder becomes a label: it is done all the same. Only what was to be deleted for good stays,
/// as nobody saw it where it is now, and the user hears of it.
#[tokio::test]
async fn what_waits_goes_on_when_folders_turn_into_labels() {
    let mut bench = Bench::at(Fake::labelled()).await;
    bench.fake.deliver(ALL_MAIL, 1, &["\\Inbox", "Travel"]);
    bench.fake.deliver(ALL_MAIL, 2, &["Travel"]);
    bench.fake.deliver(ALL_MAIL, 3, &["\\Inbox"]);
    bench.fake.deliver(ALL_MAIL, 4, &["Travel"]);
    let hidden = bench.fake.state().folders.remove(SPAM).unwrap();
    bench.start().await;
    bench.stop().await;
    let folders = bench.store.folders(bench.account).await.unwrap();
    let travel = folders.iter().find(|one| one.name.as_str() == "Travel");
    let travel = travel.unwrap().id;
    let inbox = bench.inbox().await;
    let (second, third) = (
        bench.message_in(travel, 2).await,
        bench.message_in(inbox, 3).await,
    );
    let fourth = bench.message_in(travel, 4).await;
    for (message, action) in [
        (second, MailAction::Read(true)),
        (third, MailAction::MoveTo(travel)),
    ] {
        let chosen = Chosen::Messages(vec![message]);
        bench.store.act(chosen, action).await.unwrap();
    }
    bench.delete_for_good(fourth).await;
    // Nothing of it is sent before the folders were read.
    bench.wait_long();

    bench.fake.state().folders.insert(SPAM.to_owned(), hidden);
    bench.start().await;
    // A try before that is one that failed.
    let began = Instant::now();
    loop {
        let folders = bench.store.folders(bench.account).await.unwrap();
        if folders.iter().all(|one| one.name.as_str() != "Travel") {
            break;
        }
        assert!(began.elapsed() < PATIENCE, "it is still a folder");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    // Its mail is found under All mail before any of the tries, which are minutes apart, and each once.
    let labels: &[&str] = &["Travel"];
    bench
        .until_only(&[
            (FolderRole::Inbox, 1, labels),
            (FolderRole::Archive, 2, labels),
            (FolderRole::Archive, 3, labels),
            (FolderRole::Archive, 4, labels),
        ])
        .await;
    assert_eq!(bench.until_nothing_waits().await, 1);
    let is_read = |number: u64| {
        bench.fake.folder(ALL_MAIL, |all| {
            let uid = all.uid_at_gmail(number).unwrap();
            let mail = all.mails.iter().find(|mail| mail.uid == uid).unwrap();
            mail.flags.contains("\\Seen")
        })
    };
    assert_eq!([1, 2, 3, 4].map(is_read), [false, true, false, false]);
    let there = (ALL_MAIL.to_owned(), vec!["Travel".to_owned()]);
    assert_eq!(bench.fake.whereabouts(3), Some(there.clone()));
    assert_eq!(bench.fake.whereabouts(4), Some(there));
    // They are the same ones all the way.
    for message in [second, third] {
        assert!(bench.store.message(message).await.unwrap().is_some());
    }
    bench.stop().await;
}

/// Deleting for good goes by the bin at Gmail. my-mail ended when the mail was in it, or a page says first that it left its folder: it isn't gone
/// before it is gone from there.
#[tokio::test]
async fn a_deletion_that_was_cut_off_in_the_bin_is_carried_out() {
    for has_page_first in [false, true] {
        let mut bench = Bench::at(Fake::labelled()).await;
        bench.fake.deliver(ALL_MAIL, 1, &["\\Inbox"]);
        bench.fake.deliver(ALL_MAIL, 2, &["\\Inbox"]);
        bench.start().await;
        let inbox = bench.inbox().await;
        let one = bench.message_in(inbox, 1).await;
        bench.fake.trick("UID MOVE", Trick::DoAndGo);
        bench.delete_for_good(one).await;
        bench.engine.as_ref().unwrap().changed();
        let began = Instant::now();
        while bench.fake.whereabouts(1).unwrap().0 != BIN {
            assert!(began.elapsed() < PATIENCE, "it is not moved");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        bench.stop().await;
        bench.fake.state().is_down = false;

        if has_page_first {
            bench.wait_long();
        }
        bench.start().await;
        if has_page_first {
            assert_eq!(bench.store.waiting_steps().await.unwrap(), 1);
            assert_eq!(bench.fake.whereabouts(1).unwrap().0, BIN);
        }
        assert_eq!(bench.until_nothing_waits().await, 0, "{has_page_first}");
        assert_eq!(bench.fake.whereabouts(1), None, "{has_page_first}");
        assert_eq!(bench.fake.count_at_gmail(), 1);
        bench.engine.as_ref().unwrap().refresh();
        bench.until_only(&[(FolderRole::Inbox, 2, &[])]).await;
        bench.stop().await;
    }
}

/// What the user does goes there, and a message that moved is the same one under its new id.
#[tokio::test]
async fn what_the_user_does_reaches_the_server() {
    let mut bench = Bench::new(3).await;
    bench.start().await;
    let folders = bench.store.folders(bench.account).await.unwrap();
    let archive = folders
        .iter()
        .find(|one| one.role == FolderRole::Archive)
        .unwrap();
    let messages = bench.messages().await;
    let moved = messages
        .iter()
        .find(|one| one.subject.as_str() == "Number 2")
        .unwrap();
    for action in [MailAction::Read(true), MailAction::MoveTo(archive.id)] {
        let chosen = Chosen::Messages(vec![moved.id]);
        bench.store.act(chosen, action).await.unwrap();
    }
    bench.engine.as_ref().unwrap().changed();
    let began = Instant::now();
    while bench.store.waiting_steps().await.unwrap() > 0 {
        assert!(began.elapsed() < PATIENCE, "it still waits");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(bench.fake.inbox(|inbox| inbox.uids()), [1, 3]);
    let there = bench
        .fake
        .folder("Archive", |archive| archive.mails.clone());
    assert_eq!(there.len(), 1);
    assert!(there[0].flags.contains("\\Seen"));
    let [here] = common::messages(&bench.store, archive.id)
        .await
        .try_into()
        .unwrap();
    assert_eq!((here.id, here.read), (moved.id, true));
    assert_ne!(here.server_id, moved.server_id);
    assert_eq!(bench.store.take_failures().await.unwrap(), []);
    bench.stop().await;
}

/// While my-mail was away, another program moved a message the user had deleted here. The first look says so, and it is found by
/// what it is known by, and deleted there.
#[tokio::test]
async fn a_message_that_was_moved_away_is_found() {
    let (bench, one, failures) = deleted_and_moved_away(1).await;
    assert_eq!(failures, 0);
    assert_eq!(bench.counts(), (0, 1));
    let kept = bench.store.message(one).await.unwrap();
    assert!(kept.is_some(), "the same message, with its number");
}

/// Of two that are the same in everything nobody can say which it is: neither is touched, the asking ends, and the user hears of
/// what was not done.
#[tokio::test]
async fn a_message_nobody_can_tell_from_another_is_given_up() {
    let (bench, _, failures) = deleted_and_moved_away(2).await;
    assert_eq!(failures, 1);
    assert_eq!(bench.counts(), (2, 0));
}

/// A message the user deleted here, and that is `times` times in the archive by then. When nothing waits any more: the message,
/// and how many failures there are to tell.
async fn deleted_and_moved_away(times: usize) -> (Bench, MessageId, usize) {
    let mut bench = Bench::new(3).await;
    bench.start().await;
    let messages = bench.messages().await;
    let one = messages
        .iter()
        .find(|one| one.subject.as_str() == "Number 2")
        .unwrap()
        .id;
    bench.stop().await;
    let mail = bench.fake.inbox(|inbox| inbox.remove(2).unwrap());
    bench.fake.folder("Archive", |archive| {
        for _ in 0..times {
            archive.add(&mail.raw);
            archive
                .mails
                .last_mut()
                .unwrap()
                .received
                .clone_from(&mail.received);
        }
    });
    let chosen = Chosen::Messages(vec![one]);
    bench.store.act(chosen, MailAction::Delete).await.unwrap();
    bench.start().await;
    let failures = bench.until_nothing_waits().await;
    bench.stop().await;
    (bench, one, failures)
}

/// What the user did, and which messages are which, outlives other numbers: when it happens, and when my-mail was not there.
#[tokio::test]
async fn messages_are_the_same_ones_in_a_folder_numbered_anew() {
    for runs in [true, false] {
        let mut bench = Bench::new(700).await;
        bench.start().await;
        let before = bench.messages().await;
        assert_eq!(before.len(), 700);
        if !runs {
            bench.stop().await;
        }
        bench.fake.inbox(|inbox| {
            inbox.validity = 8;
            // The others moved up.
            inbox.remove(1).unwrap();
            for one in &mut inbox.mails {
                one.uid -= 1;
            }
            inbox.next -= 1;
        });
        if runs {
            bench.engine.as_ref().unwrap().refresh();
        } else {
            bench.start().await;
        }
        let is_new = |message: &MessageSummary| message.server_id.as_str().contains(".8.");
        bench
            .until(|messages| messages.len() == 699 && messages.iter().all(is_new))
            .await;
        let numbers = |messages: &[MessageSummary]| {
            let mut all: Vec<_> = messages
                .iter()
                .filter(|message| message.subject.as_str() != "Number 1")
                .map(|message| (message.id, message.subject.to_string()))
                .collect();
            all.sort();
            all
        };
        assert_eq!(numbers(&bench.messages().await), numbers(&before));
        bench.stop().await;
    }
}

/// The only mail of the bin waits to be deleted for good, and is gone when the bin is numbered anew: nobody can say what became of it. The user is told
/// once, and nothing waits for ever.
#[tokio::test]
async fn a_deletion_ends_when_its_mail_is_not_found_under_the_new_numbers() {
    // While my-mail runs, before it starts, and when it ended just before the search.
    for (runs, was_cut_off) in [(true, false), (false, false), (false, true)] {
        let mut bench = Bench::new(1).await;
        bench.start().await;
        let chosen = Chosen::Messages(vec![bench.messages().await[0].id]);
        bench
            .store
            .act(chosen.clone(), MailAction::Delete)
            .await
            .unwrap();
        bench.engine.as_ref().unwrap().changed();
        assert_eq!(bench.until_nothing_waits().await, 0);
        bench.engine.as_ref().unwrap().refresh();
        bench.up_to_date().await;
        if !runs {
            bench.stop().await;
        }
        let asked = bench.store.act(chosen, MailAction::Delete).await.unwrap();
        bench.fake.folder("Trash", |trash| {
            trash.mails.clear();
            trash.validity += 1;
        });
        bench
            .store
            .delete_forever(asked.ask.unwrap())
            .await
            .unwrap();
        if was_cut_off {
            let folders = bench.store.folders(bench.account).await.unwrap();
            let bin = folders
                .iter()
                .find(|one| one.role == FolderRole::DeletedItems);
            let bin = bin.unwrap().id;
            bench.store.restart_message_sync(bin).await.unwrap();
        }
        if runs {
            bench.engine.as_ref().unwrap().changed();
            bench.engine.as_ref().unwrap().refresh();
        } else {
            bench.start().await;
        }
        let began = Instant::now();
        while bench.store.waiting_steps().await.unwrap() > 0 {
            assert!(began.elapsed() < PATIENCE, "it waits for ever");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let failures = bench.store.take_failures().await.unwrap();
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].reason, FailureReason::MovedElsewhere);
        assert_eq!(bench.store.take_failures().await.unwrap(), []);
        bench.stop().await;
    }
}

/// A server that says `OK` and does nothing is told a few times, with pauses, and then the user hears of it. The mail stays.
#[tokio::test]
async fn a_server_that_only_says_ok_is_not_told_for_ever() {
    let ways = [
        (EVERYTHING, "UID MOVE", true),
        ("IMAP4rev1 MOVE", "UID MOVE", true),
        ("IMAP4rev1 UIDPLUS", "UID COPY", true),
        ("IMAP4rev1", "UID COPY", true),
        (EVERYTHING, "UID STORE", false),
    ];
    for (capabilities, command, moves) in ways {
        let mut bench = Bench::new(2).await;
        capabilities.clone_into(&mut bench.fake.state().capabilities);
        bench.start().await;
        for _ in 0..100 {
            let ok = Trick::Say("{tag} OK done\r\n".to_owned());
            bench.fake.trick(command, ok);
        }
        let folders = bench.store.folders(bench.account).await.unwrap();
        let archive = folders.iter().find(|one| one.role == FolderRole::Archive);
        let action = if moves {
            MailAction::MoveTo(archive.unwrap().id)
        } else {
            MailAction::Read(true)
        };
        let one = bench.messages().await[0].id;
        let chosen = Chosen::Messages(vec![one]);
        bench.store.act(chosen, action).await.unwrap();
        bench.engine.as_ref().unwrap().changed();
        // The first pause is one: nothing more is said until it is over.
        let began = Instant::now();
        while bench.fake.count(command) == 0 {
            assert!(began.elapsed() < PATIENCE, "it was not sent");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(bench.fake.count(command), 1, "{capabilities} {command}");
        assert_eq!(bench.until_nothing_waits().await, 1, "{capabilities}");
        let told = bench.fake.count(command);
        assert!((2..=6).contains(&told), "{capabilities} {command}: {told}");
        assert_eq!(bench.fake.inbox(|inbox| inbox.uids()), [1, 2]);
        assert_eq!(bench.counts(), (0, 0));
        assert!(bench.fake.inbox(|inbox| {
            let mut mails = inbox.mails.iter();
            mails.all(|mail| mail.flags.is_empty())
        }));
        bench
            .until(|messages| messages.len() == 2 && messages.iter().all(|one| !one.read))
            .await;
        bench.stop().await;
    }
}

/// The server is away or busy at every try, for more tries than a change that fails gets: the user's change waits, and goes through in
/// the end.
#[tokio::test]
async fn a_busy_server_ends_no_change() {
    let ways = [
        (EVERYTHING, "UID STORE", "NO [UNAVAILABLE] later"),
        (EVERYTHING, "UID STORE", "NO Please try again later."),
        (EVERYTHING, "UID MOVE", "NO [INUSE] later"),
        ("IMAP4rev1 UIDPLUS", "UID COPY", "NO [UNAVAILABLE] later"),
    ];
    for (capabilities, command, says) in ways {
        let mut bench = Bench::new(2).await;
        capabilities.clone_into(&mut bench.fake.state().capabilities);
        bench.start().await;
        for _ in 0..40 {
            let busy = Trick::Say(format!("{{tag}} {says}\r\n"));
            bench.fake.trick(command, busy);
        }
        let folders = bench.store.folders(bench.account).await.unwrap();
        let archive = folders.iter().find(|one| one.role == FolderRole::Archive);
        let is_flag = command == "UID STORE";
        let action = if is_flag {
            MailAction::Read(true)
        } else {
            MailAction::MoveTo(archive.unwrap().id)
        };
        let all = bench.messages().await.iter().map(|one| one.id).collect();
        let chosen = Chosen::Messages(all);
        bench.store.act(chosen, action).await.unwrap();
        bench.engine.as_ref().unwrap().changed();
        let mut patience = Patience::new();
        while bench.store.waiting_steps().await.unwrap() > 0 {
            assert!(
                patience.lasts(bench.fake.count(command)),
                "{command} {says}: it waits"
            );
            // The server answers what it is asked meanwhile, so what it doesn't do waits by itself.
            bench.time_passes();
            bench.engine.as_ref().unwrap().changed();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(bench.store.take_failures().await.unwrap(), [], "{says}");
        assert!(bench.fake.count(command) > 40, "{command} {says}");
        if is_flag {
            assert!(bench.fake.inbox(|inbox| {
                let mut mails = inbox.mails.iter();
                mails.all(|mail| mail.flags.contains("\\Seen"))
            }));
        } else {
            assert_eq!(bench.counts(), (2, 0), "{capabilities}");
            assert_eq!(bench.fake.inbox(|inbox| inbox.mails.len()), 0);
        }
        bench.stop().await;
    }
}

/// The connection breaks at every try, for much longer than a change that fails is tried: the user's change waits, and goes through
/// in the end.
#[tokio::test]
async fn a_long_outage_ends_no_change() {
    let mut bench = Bench::new(2).await;
    bench.start().await;
    for _ in 0..30 {
        bench.fake.trick("UID STORE", Trick::Cut);
    }
    let all = bench.messages().await.iter().map(|one| one.id).collect();
    let chosen = Chosen::Messages(all);
    bench
        .store
        .act(chosen, MailAction::Read(true))
        .await
        .unwrap();
    bench.engine.as_ref().unwrap().changed();
    let mut patience = Patience::new();
    while bench.store.waiting_steps().await.unwrap() > 0 {
        assert!(
            patience.lasts(bench.fake.count("UID STORE")),
            "it still waits"
        );
        // The server answers what it is asked meanwhile, so what it doesn't do waits by itself.
        bench.time_passes();
        bench.engine.as_ref().unwrap().changed();
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(bench.store.take_failures().await.unwrap(), []);
    assert!(bench.fake.count("UID STORE") > 30);
    assert!(bench.fake.inbox(|inbox| {
        let mut mails = inbox.mails.iter();
        mails.all(|mail| mail.flags.contains("\\Seen"))
    }));
    bench.stop().await;
}

/// At a server that moves by copying, my-mail ends when the copy was made and the answer had not come. The user marks the message before
/// the next start: it is there once, and marked.
#[tokio::test]
async fn a_mark_given_while_a_move_was_cut_off_goes_with_the_message() {
    let mut bench = Bench::new(2).await;
    bench.fake = Fake::with_mails("IMAP4rev1 UIDPLUS", 2);
    bench.start().await;
    let folders = bench.store.folders(bench.account).await.unwrap();
    let archive = folders
        .iter()
        .find(|folder| folder.role == FolderRole::Archive)
        .unwrap();
    let one = bench.messages().await[0].id;
    bench.fake.trick("UID COPY", Trick::DoAndCut);
    let act = |action| bench.store.act(Chosen::Messages(vec![one]), action);
    act(MailAction::MoveTo(archive.id)).await.unwrap();
    bench.engine.as_ref().unwrap().changed();
    let began = Instant::now();
    while !bench.fake.state().tricks.is_empty() {
        assert!(began.elapsed() < PATIENCE, "nothing is copied");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    act(MailAction::Read(true)).await.unwrap();
    bench.stop().await;

    bench.start().await;
    assert_eq!(bench.until_nothing_waits().await, 0);
    assert_eq!(bench.fake.count("UID COPY"), 1);
    assert_eq!(bench.fake.inbox(|inbox| inbox.mails.len()), 1);
    let is_read = bench.fake.folder("Archive", |folder| {
        let mails = folder.mails.iter();
        mails
            .map(|mail| mail.flags.contains("\\Seen"))
            .collect::<Vec<_>>()
    });
    assert_eq!(is_read, [true]);
    let shown = common::messages(&bench.store, archive.id).await;
    assert_eq!(shown.iter().map(|one| one.read).collect::<Vec<_>>(), [true]);
    bench.stop().await;
}

/// At a server that moves by copying, my-mail ends in the middle of a move and hears nothing. Before it starts again the user marks the
/// message, and leaves it, wants it back or somewhere else, and the server numbers folders anew: it is there once, where he wants it,
/// marked, and nothing is told.
#[tokio::test]
async fn a_message_whose_move_was_cut_off_is_there_once() {
    for can in ["IMAP4rev1 UIDPLUS", "IMAP4rev1"] {
        for command in ["UID COPY", "UID STORE", "UID EXPUNGE"] {
            if command == "UID EXPUNGE" && !can.contains("UIDPLUS") {
                continue;
            }
            for (role, wanted) in [
                (FolderRole::Archive, "Archive"),
                (FolderRole::Inbox, "INBOX"),
                (FolderRole::DeletedItems, "Trash"),
            ] {
                for anew in [&[][..], &["INBOX"], &["Archive"], &["INBOX", "Archive"]] {
                    let context = format!("{can}, {command}, to {wanted}, anew {anew:?}");
                    cut_off(can, command, role, wanted, anew, &context).await;
                }
            }
        }
    }
}

/// The adapter begins nothing that is not written down, and takes "not to be had" for no answer: neither may look like a move that was
/// noted, or like one that was never begun.
#[tokio::test]
async fn what_the_store_did_not_write_down_is_not_begun() {
    let mut bench = Bench::new(2).await;
    bench.start().await;
    bench.stop().await;
    let messages = bench.messages().await;
    let ids: Vec<_> = messages.iter().map(|one| bench.server_id(one.id)).collect();
    assert_eq!(ids.len(), 2);
    let log = BegunMoves::new(bench.store.clone(), bench.account);
    let note = |id: &ServerId| (id.clone(), "copied".to_owned());
    let written = HashMap::from([note(&ids[0])]);
    assert!(log.begin(vec![note(&ids[0])]).await.is_ok());
    assert_eq!(log.begun(ids.clone()).await.unwrap(), written);

    // One of them is not here any more: nothing is written of the other either.
    let gone: ServerId = "f-1.1.99".parse().unwrap();
    assert!(log.begin(vec![note(&ids[1]), note(&gone)]).await.is_err());
    assert_eq!(log.begun(ids.clone()).await.unwrap(), written);

    // The database refuses.
    let database = rusqlite::Connection::open(bench.dir.path().join("mail.db")).unwrap();
    database
        .execute_batch(
            "CREATE TRIGGER refuse BEFORE UPDATE OF begun ON message_shadows
             BEGIN SELECT RAISE(ABORT, 'refused'); END",
        )
        .unwrap();
    assert!(log.begin(vec![note(&ids[1])]).await.is_err());
    database.execute_batch("DROP TRIGGER refuse").unwrap();
    assert_eq!(log.begun(ids.clone()).await.unwrap(), written);
    database
        .execute_batch("ALTER TABLE message_shadows RENAME COLUMN begun TO elsewhere")
        .unwrap();
    assert!(log.begun(ids).await.is_err());
}

/// A message that is deleted for good is not here any more, and what was begun of it is written down all the same: until the deletion ended.
#[tokio::test]
async fn what_was_begun_of_a_deletion_is_written_down() {
    let mut bench = Bench::new(2).await;
    bench.start().await;
    bench.stop().await;
    let messages = bench.messages().await;
    let ids: Vec<_> = messages.iter().map(|one| bench.server_id(one.id)).collect();
    bench.delete_for_good(messages[0].id).await;
    let log = || BegunMoves::new(bench.store.clone(), bench.account);
    assert!(log().begun(ids.clone()).await.unwrap().is_empty());
    let note = (ids[0].clone(), "copied".to_owned());
    log().begin(vec![note.clone()]).await.unwrap();
    assert_eq!(
        log().begun(ids.clone()).await.unwrap(),
        HashMap::from([note.clone()])
    );

    let database = rusqlite::Connection::open(bench.dir.path().join("mail.db")).unwrap();
    database
        .execute("DELETE FROM message_deletions", [])
        .unwrap();
    assert!(log().begun(ids).await.unwrap().is_empty());
    assert!(
        log().begin(vec![note]).await.is_err(),
        "nobody waits for it"
    );
}

async fn cut_off(
    can: &str,
    command: &str,
    role: FolderRole,
    wanted: &str,
    anew: &[&str],
    context: &str,
) {
    let mut bench = Bench::new(2).await;
    bench.fake = Fake::with_mails(can, 2);
    bench.start().await;
    let folders = bench.store.folders(bench.account).await.unwrap();
    let id = |role| folders.iter().find(|one| one.role == role).unwrap().id;
    let all = bench.messages().await;
    let first = all.iter().find(|one| one.subject.as_str() == "Number 1");
    let one = first.unwrap().id;
    let act = |action| bench.store.act(Chosen::Messages(vec![one]), action);
    bench.fake.trick(command, Trick::DoAndGo);
    act(MailAction::MoveTo(id(FolderRole::Archive)))
        .await
        .unwrap();
    bench.engine.as_ref().unwrap().changed();
    let began = Instant::now();
    while !bench.fake.state().is_down {
        assert!(began.elapsed() < PATIENCE, "{context}: it is not reached");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    act(MailAction::Read(true)).await.unwrap();
    if role != FolderRole::Archive {
        act(MailAction::MoveTo(id(role))).await.unwrap();
    }
    bench.stop().await;

    for name in anew {
        bench.fake.folder(name, |folder| {
            folder.validity += 1;
            folder.vanished.clear();
            for (uid, mail) in (5..).zip(&mut folder.mails) {
                mail.uid = uid;
            }
            folder.next = 9;
        });
    }
    bench.fake.state().is_down = false;
    bench.start().await;
    assert_eq!(bench.until_nothing_waits().await, 0, "{context}");
    for name in ["INBOX", "Archive", "Trash"] {
        let there = bench.fake.folder(name, |folder| {
            let mails = folder.mails.iter();
            let mails = mails.filter(|mail| !mail.flags.contains("\\Deleted"));
            let of = mails.filter(|mail| mail.raw == server::mail(1));
            of.map(|mail| mail.flags.contains("\\Seen"))
                .collect::<Vec<_>>()
        });
        let expected: &[bool] = if name == wanted { &[true] } else { &[] };
        assert_eq!(there, expected, "{context}: {name}");
    }
    // The other one stays where it was.
    let others = bench.fake.inbox(|inbox| {
        let mut mails = inbox.mails.iter();
        mails.any(|mail| mail.raw == server::mail(2))
    });
    assert!(others, "{context}");
    // Here it is the same.
    bench.engine.as_ref().unwrap().refresh();
    let began = Instant::now();
    loop {
        let mut shown = Vec::new();
        for role in [
            FolderRole::Inbox,
            FolderRole::Archive,
            FolderRole::DeletedItems,
        ] {
            let here = common::messages(&bench.store, id(role)).await;
            let here = here.iter().filter(|one| one.subject.as_str() == "Number 1");
            shown.extend(here.map(|one| (role, one.read)));
        }
        if shown == [(role, true)] {
            break;
        }
        assert!(began.elapsed() < PATIENCE, "{context}: {shown:?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    bench.stop().await;
}

/// The server has the user's folders below `prefix`, and these.
fn lay_out(fake: &Fake, prefix: &str, names: Vec<String>) {
    let mut state = fake.state();
    state.namespace = format!(r#"(("{prefix}" "/")) NIL (("" "/"))"#);
    state.folders.retain(|name, _| name == "INBOX");
    for name in names {
        let new = || server::Folder::new("");
        state.folders.entry(name).or_insert_with(new);
    }
}

/// The folder of the account with this name, of which there is one.
async fn only(store: &Store, account: AccountId, name: &str) -> Folder {
    let folders = store.folders(account).await.unwrap();
    let mut found = folders.into_iter().filter(|one| one.name.as_str() == name);
    let one = found.next().unwrap_or_else(|| panic!("no {name}"));
    assert!(found.next().is_none(), "two of {name}");
    one
}

/// A new folder in `parent`, and the step that made it.
async fn make(
    store: &Store,
    account: AccountId,
    parent: Option<FolderId>,
    name: &str,
) -> (FolderId, StepId) {
    let made = store.create_folder(account, parent, name.to_owned(), None);
    let (id, acted) = made.await.unwrap().unwrap();
    (id, acted.done.unwrap().step)
}

/// Everything that is made at the top of a mailbox or goes there, at servers that have the top in three places: beside the inbox, inside it, and inside
/// it with other people's folders beside it. What is there once is not made a second time.
#[tokio::test]
async fn the_top_is_where_the_server_has_it() {
    for (prefix, beside) in [("", None), ("INBOX/", None), ("INBOX/", Some("Team"))] {
        let mut bench = Bench::new(3).await;
        let there = |names: &[&str]| {
            let mut all: Vec<String> = names.iter().map(|name| format!("{prefix}{name}")).collect();
            all.extend(beside.map(str::to_owned));
            all.push("INBOX".to_owned());
            all.sort();
            all
        };
        lay_out(&bench.fake, prefix, there(&["Trash", "Work"]));
        let on_server = |bench: &Bench| -> Vec<String> {
            let state = bench.fake.state();
            state.folders.keys().cloned().collect()
        };
        bench.start().await;
        let store = bench.store.clone();
        let account = bench.account;
        let ids: Vec<MessageId> = bench.messages().await.iter().map(|one| one.id).collect();
        let [first, second, third] = ids.try_into().unwrap();
        let act = async |message, action| {
            let chosen = Chosen::Messages(vec![message]);
            store.act(chosen, action).await.unwrap();
        };
        let folder = |name: &'static str| only(&store, account, name);
        act(first, MailAction::Archive).await;
        let (sent, _) = make(&store, account, None, "Sent").await;
        let (plans, made) = make(&store, account, None, "Plans").await;
        let later = Timestamp::from_unix_millis(Timestamp::now().unix_millis() + 3_600_000);
        act(second, MailAction::Snooze(later)).await;
        let work = folder("Work").await.id;
        let (inner, _) = make(&store, account, Some(work), "Inner").await;
        assert_eq!(bench.until_nothing_waits().await, 0, "{prefix} {beside:?}");
        assert_eq!(
            on_server(&bench),
            there(&[
                "Archive",
                "Plans",
                "Sent",
                "Snoozed",
                "Trash",
                "Work",
                "Work/Inner"
            ])
        );
        store.move_folder(inner, None).await.unwrap().unwrap();
        assert_eq!(bench.until_nothing_waits().await, 0, "{prefix} {beside:?}");
        let all = there(&[
            "Archive", "Inner", "Plans", "Sent", "Snoozed", "Trash", "Work",
        ]);
        assert_eq!(on_server(&bench), all);

        // The list says the same, and what was made is found again.
        bench.engine.as_ref().unwrap().refresh();
        bench.up_to_date().await;
        for name in ["Archive", "Inner", "Plans", "Sent", "Snoozed"] {
            let one = folder(name).await;
            assert_eq!(
                (one.parent, one.server_id.is_provisional()),
                (None, false),
                "{name}"
            );
        }
        assert_eq!(folder("Sent").await.id, sent);
        assert_eq!(folder("Plans").await.id, plans);
        assert_eq!(folder("Sent").await.role, FolderRole::SentItems);
        act(third, MailAction::Archive).await;
        assert_eq!(bench.until_nothing_waits().await, 0);
        let archive = folder("Archive").await.id;
        assert_eq!(common::messages(&store, archive).await.len(), 2);
        assert_eq!(on_server(&bench), all);

        // Back again: the archived message, the moved folder, and the new one.
        store.undo(None).await.unwrap().unwrap();
        store.move_folder(inner, Some(work)).await.unwrap().unwrap();
        store.undo(None).await.unwrap().unwrap();
        store.undo(Some(made)).await.unwrap().unwrap();
        assert_eq!(bench.until_nothing_waits().await, 0, "{prefix} {beside:?}");
        let left = on_server(&bench);
        let at = |name: &str| left.contains(&format!("{prefix}{name}"));
        // "Sent" is where the mailbox keeps what was sent by now, so it would stay.
        assert!(
            at("Inner") && !at("Work/Inner") && at("Sent") && !at("Plans"),
            "{left:?}"
        );
        assert_eq!(common::messages(&store, archive).await.len(), 1);
        bench.stop().await;
    }
}
