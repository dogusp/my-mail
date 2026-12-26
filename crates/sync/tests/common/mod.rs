//! Shared pieces of the engine's tests: the fake mailbox, and a bench with an engine over a
//! temporary store.

#![allow(dead_code, reason = "each test file uses a different part")]

pub(crate) mod fake;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use fake::{FakeGraph, FakeTokens};
use my_mail_graph::GraphClient;
use my_mail_model::{
    AccountId, AppRegistration, DisplayName, FlagStatus, Folder, FolderId, FolderRole, Grouping,
    IdentityKey, ListScope, ListView, MailAction, MessageSummary, NewAccount,
};
use my_mail_store::{Acted, Chosen, StepFailure, Store, StoreError, WindowStart};
use my_mail_sync::{
    Activity, Backoff, Connectivity, Engine, Notice, Parts, SyncConfig, SyncStatus,
};
use tempfile::TempDir;
use tokio::sync::{mpsc, watch};

/// Generous: a busy CI machine.
pub(crate) const PATIENCE: Duration = Duration::from_secs(20);

/// How long anything may take that comes in several notices. Each of them in time is not enough: an engine that tries again and again tells
/// of every try.
pub(crate) const ALL_PATIENCE: Duration = Duration::from_secs(120);

/// Waits for something that takes as many tries as it takes, however slow the computer is, but not for an engine that has stopped trying.
pub(crate) struct Patience {
    tries: usize,
    since: std::time::Instant,
}

impl Patience {
    pub(crate) fn new() -> Self {
        Self {
            tries: 0,
            since: std::time::Instant::now(),
        }
    }

    /// The engine has tried `tries` times by now. Answers `false` when the last one is [`PATIENCE`] ago.
    pub(crate) fn lasts(&mut self, tries: usize) -> bool {
        if tries > self.tries {
            *self = Self {
                tries,
                since: std::time::Instant::now(),
            };
        }
        self.since.elapsed() < PATIENCE
    }
}

pub(crate) async fn in_time<T>(what: impl Future<Output = T>) -> T {
    tokio::time::timeout(ALL_PATIENCE, what)
        .await
        .expect("it happens in time")
}

/// Checks only when asked to (every regular interval is an hour), and short waits after
/// failures.
pub(crate) fn on_demand() -> SyncConfig {
    let mut config = SyncConfig::default();
    config.watched_every = Duration::from_secs(3600);
    config.folders_every = Duration::from_secs(3600);
    config.others_every = Duration::from_secs(3600);
    config.fresh_for = Duration::ZERO;
    config.backoff = Backoff {
        first: Duration::from_millis(40),
        longest: Duration::from_millis(200),
    };
    config.offline_backoff = config.backoff;
    config.message_backoff = config.backoff;
    config
}

/// An account in a store, without an engine.
pub(crate) async fn account(store: &Store, n: u8) -> AccountId {
    let guid = |tail: u8| format!("00000000-0000-4000-8000-0000000000{tail:02x}");
    store
        .add_account(NewAccount::microsoft(
            IdentityKey {
                tenant_id: guid(0xaa).parse().unwrap(),
                object_id: guid(n).parse().unwrap(),
            },
            format!("me{n}@example.com").parse().unwrap(),
            DisplayName::new("Test Person"),
            AppRegistration::MyMail,
        ))
        .await
        .unwrap()
        .id
}

/// One account's engine with everything around it.
pub(crate) struct Bench {
    pub(crate) fake: FakeGraph,
    pub(crate) tokens: Arc<FakeTokens>,
    pub(crate) store: Store,
    pub(crate) dir: TempDir,
    pub(crate) account: AccountId,
    pub(crate) network: watch::Sender<Connectivity>,
    pub(crate) config: SyncConfig,
    pub(crate) opened: Option<ListScope>,
    engine: Option<Engine>,
    sender: mpsc::UnboundedSender<(AccountId, Notice)>,
    notices: mpsc::UnboundedReceiver<(AccountId, Notice)>,
    /// Every notice taken so far.
    pub(crate) heard: Vec<Notice>,
}

impl Bench {
    /// A mailbox and an empty store; the engine is not started yet.
    pub(crate) async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        let account = account(&store, 1).await;
        let (sender, notices) = mpsc::unbounded_channel();
        Self {
            fake: FakeGraph::start().await,
            tokens: Arc::default(),
            store,
            dir,
            account,
            network: watch::Sender::new(Connectivity::Unknown),
            config: on_demand(),
            opened: None,
            engine: None,
            sender,
            notices,
            heard: Vec::new(),
        }
    }

    pub(crate) fn start(&mut self) {
        assert!(self.engine.is_none());
        self.engine = Some(Engine::start(Parts {
            account: self.account,
            mailbox: GraphClient::new(self.fake.config(), Arc::clone(&self.tokens))
                .unwrap()
                .into(),
            store: self.store.clone(),
            network: self.network.subscribe(),
            notices: self.sender.clone(),
            opened: self.opened,
            config: self.config,
        }));
    }

    pub(crate) fn engine(&self) -> &Engine {
        self.engine.as_ref().unwrap()
    }

    /// The user changed something in the store.
    pub(crate) fn changed(&self) {
        if let Some(engine) = &self.engine {
            engine.changed();
        }
    }

    pub(crate) async fn stop(&mut self) {
        self.engine.take().unwrap().stop().await;
        while let Ok((_, notice)) = self.notices.try_recv() {
            self.heard.push(notice);
        }
    }

    /// A mailbox with four messages in the Inbox and one in the folder Work, all of it here.
    pub(crate) async fn ready() -> Self {
        let mut bench = Self::new().await;
        {
            let mut mailbox = bench.fake.mailbox();
            mailbox.fill("f-inbox", 4);
            mailbox.add_folder("work", "root");
            mailbox.fill("work", 1);
        }
        bench.start();
        bench.up_to_date().await;
        bench
    }

    pub(crate) async fn chosen(&self, servers: &[&str]) -> Chosen {
        let mut ids = Vec::new();
        for folder in self.folders().await.into_values() {
            for message in messages(&self.store, folder.id).await {
                if servers.contains(&message.server_id.as_str()) {
                    ids.push(message.id);
                }
            }
        }
        assert_eq!(ids.len(), servers.len());
        Chosen::Messages(ids)
    }

    /// Does it here and tells the engine.
    pub(crate) async fn act(&self, servers: &[&str], action: MailAction) -> Acted {
        let chosen = self.chosen(servers).await;
        let acted = self.store.act(chosen, action).await.unwrap();
        self.engine().changed();
        acted
    }

    pub(crate) async fn failures(&self) -> Vec<StepFailure> {
        self.store.take_failures().await.unwrap()
    }

    /// The program is killed and started again: the engine is dropped in the middle of whatever it does, the
    /// store is never closed, and a new one opens what lies on the disk at that moment.
    pub(crate) async fn kill(&mut self) {
        self.stop().await;
        let left = tempfile::tempdir().unwrap();
        for file in std::fs::read_dir(self.dir.path()).unwrap() {
            let file = file.unwrap();
            // The index of the log lives in memory only and is made anew from the log. Windows lets nobody read it while it is locked.
            let is_index = file.file_name().to_string_lossy().ends_with("-shm");
            if file.file_type().unwrap().is_file() && !is_index {
                std::fs::copy(file.path(), left.path().join(file.file_name())).unwrap();
            }
        }
        self.store = Store::open(left.path()).await.unwrap();
        self.dir = left;
    }

    /// The next notice.
    pub(crate) async fn notice(&mut self) -> Notice {
        let (account, notice) = tokio::time::timeout(PATIENCE, self.notices.recv())
            .await
            .expect("a notice in time")
            .unwrap();
        assert_eq!(account, self.account);
        self.heard.push(notice.clone());
        notice
    }

    /// The first notice `wanted` says yes to.
    pub(crate) async fn until(&mut self, wanted: impl Fn(&Notice) -> bool) -> Notice {
        in_time(async {
            loop {
                let notice = self.notice().await;
                if wanted(&notice) {
                    return notice;
                }
            }
        })
        .await
    }

    /// The first status whose activity `wanted` says yes to.
    pub(crate) async fn status(&mut self, wanted: impl Fn(&Activity) -> bool) -> SyncStatus {
        let notice = self
            .until(|notice| matches!(notice, Notice::Status(status) if wanted(&status.activity)))
            .await;
        match notice {
            Notice::Status(status) => status,
            _ => unreachable!(),
        }
    }

    pub(crate) async fn up_to_date(&mut self) -> SyncStatus {
        self.status(|activity| *activity == Activity::UpToDate)
            .await
    }

    /// Asks for new mail and waits until the account is up to date.
    pub(crate) async fn refresh(&mut self) -> SyncStatus {
        self.engine().refresh();
        self.status(|activity| *activity == Activity::Syncing).await;
        self.up_to_date().await
    }

    /// Waits until the server has everything the user changed.
    pub(crate) async fn sent(&mut self) {
        let started = std::time::Instant::now();
        while self.store.waiting_steps().await.unwrap() > 0 {
            assert!(started.elapsed() < PATIENCE, "changes are still waiting");
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }

    /// The same, while time passes quickly. However long it takes: only an engine that sends nothing more is not waited for.
    pub(crate) async fn sent_in_the_end(&mut self) {
        let mut patience = Patience::new();
        while self.store.waiting_steps().await.unwrap() > 0 {
            let writes = self.fake.mailbox().writes.len();
            assert!(patience.lasts(writes), "changes are still waiting");
            self.time_passes();
            self.engine().changed();
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Whatever was put off, for half a minute or longer, is due.
    pub(crate) fn time_passes(&self) {
        let database = rusqlite::Connection::open(self.dir.path().join("mail.db")).unwrap();
        database.busy_timeout(Duration::from_secs(20)).unwrap();
        for table in [
            "message_shadows",
            "message_deletions",
            "folder_changes",
            "categories",
            "sender_rules",
        ] {
            let sql =
                format!("UPDATE {table} SET retry_at = 0 * retry_at, held_until = 0 * held_until");
            database.execute(&sql, []).unwrap();
        }
    }

    /// Asserts that no notice comes for a short while.
    pub(crate) async fn quiet(&mut self) {
        if let Ok(Some((_, notice))) =
            tokio::time::timeout(Duration::from_millis(150), self.notices.recv()).await
        {
            panic!("expected silence, got {notice:?}");
        }
    }

    pub(crate) async fn folders(&self) -> BTreeMap<String, Folder> {
        self.store
            .folders(self.account)
            .await
            .unwrap()
            .into_iter()
            .map(|folder| (folder.server_id.to_string(), folder))
            .collect()
    }

    pub(crate) async fn folder(&self, server: &str) -> FolderId {
        self.folders().await[server].id
    }

    /// The stored messages of a folder, newest first.
    pub(crate) async fn messages(&self, server: &str) -> Vec<MessageSummary> {
        messages(&self.store, self.folder(server).await).await
    }

    pub(crate) async fn ids(&self, server: &str) -> Vec<String> {
        self.messages(server)
            .await
            .iter()
            .map(|message| message.server_id.to_string())
            .collect()
    }

    /// Asserts that the store holds exactly what the mailbox does: the folders with their names,
    /// places and roles, and the messages of every folder that is shown.
    pub(crate) async fn assert_same(&self) {
        let stored = self.folders().await;
        let (folders, mailbox) = {
            let mailbox = self.fake.mailbox();
            (mailbox.folders.clone(), mailbox.messages.clone())
        };
        let hidden = |id: &str| {
            let mut at = id.to_owned();
            while let Some(folder) = folders.get(&at) {
                if folder.hidden {
                    return true;
                }
                at.clone_from(&folder.parent);
            }
            false
        };
        let mail: Vec<&String> = folders
            .iter()
            .filter(|(_, folder)| !folder.search)
            .map(|(id, _)| id)
            .collect();
        assert_eq!(stored.keys().collect::<Vec<_>>(), mail);
        for (id, folder) in &stored {
            let there = &folders[id];
            assert_eq!(folder.name.as_str(), there.name, "{id}");
            assert_eq!(folder.hidden, there.hidden, "{id}");
            assert_eq!(folder.parent.as_ref().unwrap().as_str(), there.parent);
            assert_eq!(folder.role, role(id), "{id}");
            if hidden(id) {
                continue;
            }
            let mut expected: Vec<_> = mailbox
                .iter()
                .filter(|(_, message)| message.folder == *id)
                .map(|(id, message)| {
                    (
                        id.clone(),
                        message.subject.clone(),
                        message.read,
                        format!("{:?}", status(&message.flag)),
                        message.focused,
                        message.categories.clone(),
                    )
                })
                .collect();
            expected.sort();
            let mut found: Vec<_> = messages(&self.store, folder.id)
                .await
                .into_iter()
                .map(|message| {
                    (
                        message.server_id.to_string(),
                        message.subject.to_string(),
                        message.read,
                        format!("{:?}", message.flag),
                        message.classification == my_mail_model::Classification::Focused,
                        message
                            .categories
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>(),
                    )
                })
                .collect();
            found.sort();
            assert_eq!(found, expected, "the messages of {id}");
        }
    }
}

fn status(flag: &str) -> FlagStatus {
    match flag {
        "flagged" => FlagStatus::Flagged,
        "complete" => FlagStatus::Complete,
        _ => FlagStatus::NotFlagged,
    }
}

pub(crate) fn role(server: &str) -> FolderRole {
    match server {
        "f-inbox" => FolderRole::Inbox,
        "f-drafts" => FolderRole::Drafts,
        "f-sent" => FolderRole::SentItems,
        "f-deleted" => FolderRole::DeletedItems,
        "f-junk" => FolderRole::JunkEmail,
        "f-archive" => FolderRole::Archive,
        _ => FolderRole::Regular,
    }
}

/// Every message of a folder, newest first.
pub(crate) async fn messages(store: &Store, folder: FolderId) -> Vec<MessageSummary> {
    messages_if_there(store, folder).await.unwrap()
}

/// Every message of a folder, newest first, or `None` when the folder is not in the store.
pub(crate) async fn messages_if_there(
    store: &Store,
    folder: FolderId,
) -> Option<Vec<MessageSummary>> {
    let mut view = ListView::new(ListScope::Folder(folder));
    view.grouping = Grouping::Messages;
    let window = match store.list_window(view, WindowStart::Offset(0), 1000).await {
        Err(StoreError::FolderNotFound { id }) if id == folder => return None,
        window => window.unwrap(),
    };
    Some(window.rows.into_iter().map(|row| row.message).collect())
}
