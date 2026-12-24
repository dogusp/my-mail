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
    AccountId, Capabilities, FailureReason, FolderId, FolderRole, MailAction, MessageId,
    MessageSummary, ServerId,
};
use my_mail_provider::Client;
use my_mail_provider::imap::{AnyCredentials, ImapMailbox, MoveLog};
use my_mail_store::{Chosen, Store};
use my_mail_sync::{Activity, BegunMoves, Connectivity, Engine, Notice, Parts};
use server::{EVERYTHING, Fake, PASSWORD, Passwords, Trick, mail};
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
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        let account = common::account(&store, 1).await;
        let (sender, notices) = mpsc::unbounded_channel();
        Self {
            fake: Fake::with_mails(EVERYTHING, count),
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
        let due = "UPDATE message_shadows SET retry_at = 0 * retry_at, held_until = 0 * held_until";
        database.execute(due, []).unwrap();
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
