//! The hub over a real store, with fake mailboxes (`wiremock`) behind the engines.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use my_mail_auth::AccessToken;
use my_mail_graph::{AccessTokens, GraphConfig, TokenProblem, TokenUnavailable};
use my_mail_model::{
    AccountId, AppRegistration, Classification, ConversationKey, DisplayName, FolderId, FolderRole,
    Grouping, IdentityKey, ListFilter, ListScope, ListView, NewAccount, SortBy,
};
use my_mail_store::{ConversationWindow, MAX_WINDOW, PaneRow, Store, Window, WindowStart};
use my_mail_sync::{Activity, Backoff, Connectivity, SyncConfig};
use serde_json::json;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use self::fake::{FakeGraph, FakeTokens, error};
use super::{
    AccountFolders, CalendarsAt, Favourites, Input, ListChange, ListClosed, ListId, ListState,
    ListUpdate, MailCommand, MailConfig, MailEvent, Mailbox, NoCalendars, WindowProblem,
};
use crate::accounts::tokens::Mailboxes;
use crate::event::EventSink;
use crate::{Event, Events};

/// The sync crate's fake Microsoft Graph.
#[path = "../../../sync/tests/common/fake.rs"]
pub(crate) mod fake;

mod acting;
mod beside;
mod drafts;

const PATIENCE: Duration = Duration::from_secs(20);

/// A mailbox's token source, which notes when its sign-in is refused.
#[derive(Clone, Default)]
struct Tokens {
    source: Arc<FakeTokens>,
    refused: Arc<std::sync::Mutex<Vec<Option<String>>>>,
    /// A server of its own for the calendars; otherwise they are where the mail is.
    calendars: Option<my_mail_dav::Dav>,
}

impl AccessTokens for Tokens {
    fn access_token(&self) -> impl Future<Output = Result<AccessToken, TokenUnavailable>> + Send {
        self.source.access_token()
    }

    fn reject(&self, refused: &AccessToken) -> impl Future<Output = ()> + Send {
        self.source.reject(refused)
    }
}

impl Mailbox for Tokens {
    fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.source, &other.source)
    }

    fn refused(&self, claims: Option<String>) {
        self.refused.lock().unwrap().push(claims);
    }

    fn calendars_at(
        &self,
        _: Option<&my_mail_model::DavServer>,
    ) -> impl Future<Output = Result<CalendarsAt, NoCalendars>> + Send {
        let own = self.calendars.clone();
        std::future::ready(Ok(own.map_or(CalendarsAt::Microsoft, |client| {
            CalendarsAt::Server(Box::new(client))
        })))
    }
}

/// Checks only when asked, and waits little after failures.
fn on_demand() -> SyncConfig {
    let hour = Duration::from_secs(3600);
    let mut config = SyncConfig::default();
    config.watched_every = hour;
    config.folders_every = hour;
    config.others_every = hour;
    config.fresh_for = Duration::ZERO;
    config.backoff = Backoff {
        first: Duration::from_millis(40),
        longest: Duration::from_millis(200),
    };
    config
}

/// The hub with everything around it. All accounts share one fake mailbox, which is enough here:
/// each has its own folders and messages in the store.
struct Bench {
    fake: FakeGraph,
    store: Store,
    mailboxes: watch::Sender<Mailboxes<Tokens>>,
    network: watch::Sender<Connectivity>,
    clients: super::clients::Clients<Tokens>,
    inputs: mpsc::UnboundedSender<Input>,
    events: Events,
    hub: JoinHandle<()>,
    heard: Vec<MailEvent>,
    lists: AtomicU32,
    dir: tempfile::TempDir,
}

impl Bench {
    async fn new(accounts: u8, prepare: impl FnOnce(&mut fake::State)) -> Self {
        let fake = FakeGraph::start().await;
        prepare(&mut fake.mailbox());
        let graph = fake.config();
        Self::with_graph(accounts, fake, graph).await
    }

    async fn with_graph(accounts: u8, fake: FakeGraph, graph: GraphConfig) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        let mut boxes = Vec::new();
        for n in 1..=accounts {
            boxes.push((account(&store, n).await, Tokens::default()));
        }
        let mailboxes = watch::Sender::new(boxes);
        let network = watch::Sender::new(Connectivity::Unknown);
        let (tx, rx) = mpsc::unbounded_channel();
        let clients = super::clients::Clients::new(graph.clone(), store.clone());
        let opened = super::open(
            MailConfig::default()
                .with_graph(graph)
                .with_sync(on_demand()),
            clients.clone(),
            super::News::default(),
            store.clone(),
            mailboxes.subscribe(),
            network.subscribe(),
            EventSink::new(tx),
        );
        Self {
            fake,
            store,
            mailboxes,
            network,
            clients,
            inputs: opened.inputs,
            events: Events::new(rx),
            hub: tokio::spawn(opened.run),
            heard: Vec::new(),
            lists: AtomicU32::new(0),
            dir,
        }
    }

    fn account(&self, index: usize) -> AccountId {
        self.mailboxes.borrow()[index].0
    }

    fn send(&self, command: MailCommand) {
        self.inputs.send(Input::Command(command)).unwrap();
    }

    async fn event(&mut self) -> MailEvent {
        let event = tokio::time::timeout(PATIENCE, self.events.recv())
            .await
            .expect("an event in time")
            .unwrap();
        let Event::Mail(event) = event else {
            panic!("{event:?}");
        };
        self.heard.push(event.clone());
        event
    }

    async fn until(&mut self, wanted: impl Fn(&MailEvent) -> bool) -> MailEvent {
        loop {
            let event = self.event().await;
            if wanted(&event) {
                return event;
            }
        }
    }

    /// Waits until the account is told to be up to date, unless it was since the last
    /// [`Bench::refresh_after`].
    async fn synced(&mut self, account: AccountId) {
        let done = |event: &MailEvent| {
            matches!(event, MailEvent::Sync(sync)
                if sync.account == account && sync.status.activity == Activity::UpToDate)
        };
        if !self.heard.iter().any(done) {
            self.until(done).await;
        }
    }

    /// Lets everything on its way arrive and forgets it, then does something to the mailbox and
    /// asks for new mail.
    async fn refresh_after(&mut self, change: impl FnOnce(&mut fake::State)) {
        let pause = Duration::from_millis(400);
        while let Ok(event) = tokio::time::timeout(pause, self.events.recv()).await {
            assert!(event.is_some());
        }
        self.heard.clear();
        change(&mut self.fake.mailbox());
        self.send(MailCommand::Refresh);
    }

    /// The next update of the open list.
    async fn list(&mut self) -> ListUpdate {
        match self
            .until(|event| matches!(event, MailEvent::ListChanged(_)))
            .await
        {
            MailEvent::ListChanged(update) => update,
            _ => unreachable!(),
        }
    }

    /// The next update of the open list that names messages: one that only counts what the next
    /// one names may come before it.
    async fn named(&mut self) -> ListUpdate {
        loop {
            let update = self.list().await;
            if update_of(&update.change) != (0, 0, 0) {
                return update;
            }
        }
    }

    fn open_list(&self, view: ListView) -> ListId {
        let list = ListId(self.lists.fetch_add(1, Ordering::SeqCst).into());
        self.send(MailCommand::OpenList { list, view });
        list
    }

    async fn window(
        &mut self,
        list: ListId,
        start: WindowStart,
        limit: usize,
    ) -> Result<Window, WindowProblem> {
        self.send(MailCommand::RequestWindow {
            list,
            request: 77,
            start,
            limit,
        });
        match self
            .until(|event| matches!(event, MailEvent::Window(_)))
            .await
        {
            MailEvent::Window(answer) => {
                assert_eq!((answer.list, answer.request), (list, 77));
                answer.result
            }
            _ => unreachable!(),
        }
    }

    async fn ids(&mut self, list: ListId) -> Vec<String> {
        self.window(list, WindowStart::Offset(0), 100)
            .await
            .unwrap()
            .rows
            .iter()
            .map(|row| row.message.server_id.to_string())
            .collect()
    }

    async fn folder(&self, account: AccountId, server: &str) -> FolderId {
        let folders = self.store.folders(account).await.unwrap();
        folders
            .iter()
            .find(|folder| folder.server_id.as_str() == server)
            .unwrap()
            .id
    }

    async fn quiet(&mut self) {
        let next = tokio::time::timeout(Duration::from_millis(400), self.events.recv()).await;
        if let Ok(Some(event)) = next {
            panic!("expected silence, got {event:?}");
        }
    }

    /// my-mail ends, and starts again over the same data.
    async fn starts_again(&mut self) {
        let (reply, done) = oneshot::channel();
        self.inputs.send(Input::Shutdown(reply)).unwrap();
        tokio::time::timeout(PATIENCE, done).await.unwrap().unwrap();
        (&mut self.hub).await.unwrap();
        let (tx, rx) = mpsc::unbounded_channel();
        let opened = super::open(
            MailConfig::default()
                .with_graph(self.fake.config())
                .with_sync(on_demand()),
            self.clients.clone(),
            super::News::default(),
            self.store.clone(),
            self.mailboxes.subscribe(),
            self.network.subscribe(),
            EventSink::new(tx),
        );
        (self.inputs, self.events) = (opened.inputs, Events::new(rx));
        self.hub = tokio::spawn(opened.run);
        self.heard.clear();
    }

    async fn stop(self) {
        let (reply, done) = oneshot::channel();
        self.inputs.send(Input::Shutdown(reply)).unwrap();
        tokio::time::timeout(Duration::from_secs(3), done)
            .await
            .expect("the hub stops in time")
            .unwrap();
        self.hub.await.unwrap();
        self.store.close().await.unwrap();
    }
}

async fn account(store: &Store, n: u8) -> AccountId {
    let guid = |tail: u8| format!("00000000-0000-4000-8000-0000000000{tail:02x}");
    store
        .add_account(NewAccount::microsoft(
            IdentityKey {
                tenant_id: guid(0xaa).parse().unwrap(),
                object_id: guid(n).parse().unwrap(),
            },
            "me@example.com".parse().unwrap(),
            DisplayName::new("Test Person"),
            AppRegistration::MyMail,
        ))
        .await
        .unwrap()
        .id
}

fn folder_view(folder: FolderId) -> ListView {
    ListView::new(ListScope::Folder(folder))
}

fn update_of(change: &ListChange) -> (usize, usize, usize) {
    match change {
        ListChange::Messages {
            added,
            changed,
            removed,
        } => (added.len(), changed.len(), removed.len()),
        ListChange::Everything => panic!("everything"),
    }
}

#[tokio::test]
async fn the_folder_pane_is_told_in_its_order_with_its_counts() {
    let mut bench = Bench::new(1, |mailbox| {
        mailbox.fill("f-inbox", 5);
        mailbox.read("f-inbox-0001", true);
        mailbox.fill("f-drafts", 2);
        mailbox.add_folder("f-b", "root");
        mailbox.add_folder("f-a", "root");
        mailbox.add_folder("f-under", "f-inbox");
        mailbox.add_folder("f-hidden", "root");
        mailbox.change_folder("f-hidden", |folder| folder.hidden = true);
        mailbox.flag("f-inbox-0003", true);
    })
    .await;
    let account = bench.account(0);
    // What is stored comes first: nothing yet.
    assert_eq!(
        bench.event().await,
        MailEvent::Folders(AccountFolders {
            account,
            rows: Vec::new(),
            collapsed: false,
            collapsed_unread: 0,
            snoozed: None,
            recent: Vec::new(),
            sorts_focused: true,
        })
    );
    bench.synced(account).await;
    let trees: Vec<&AccountFolders> = bench
        .heard
        .iter()
        .filter_map(|event| match event {
            MailEvent::Folders(tree) => Some(tree),
            _ => None,
        })
        .collect();
    let tree = trees.last().unwrap();
    let rows: Vec<(&str, usize, bool, u32, u32, bool)> = tree
        .rows
        .iter()
        .map(|row| {
            (
                row.name.as_str(),
                row.depth,
                row.has_children,
                row.unread,
                row.total,
                row.loaded,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("Inbox", 0, true, 4, 5, true),
            ("Folder f-under", 1, false, 0, 0, true),
            ("Drafts", 0, false, 2, 2, true),
            ("Sent Items", 0, false, 0, 0, true),
            ("Archive", 0, false, 0, 0, true),
            ("Deleted Items", 0, false, 0, 0, true),
            ("Junk Email", 0, false, 0, 0, true),
            ("Folder f-a", 0, false, 0, 0, true),
            ("Folder f-b", 0, false, 0, 0, true),
        ]
    );
    assert_eq!(tree.rows[2].role, FolderRole::Drafts);
    assert_eq!(tree.collapsed_unread, 4);
    let favourites = bench
        .heard
        .iter()
        .filter_map(|event| match event {
            MailEvent::Favourites(favourites) => Some(favourites.clone()),
            _ => None,
        })
        .next_back()
        .unwrap();
    assert_eq!(
        (
            favourites.counts.all_inboxes_unread,
            favourites.counts.flagged,
            favourites.counts.drafts
        ),
        (4, 1, 2)
    );
    assert_eq!(favourites.folders, []);
    // Nothing is told twice, unless it is asked for.
    let last = (*tree).clone();
    bench.refresh_after(|_| {}).await;
    bench.synced(account).await;
    bench.quiet().await;
    bench.heard.clear();
    bench.send(MailCommand::Query);
    bench.synced(account).await;
    assert!(bench.heard.contains(&MailEvent::Folders(last)));
    assert!(bench.heard.contains(&MailEvent::Favourites(favourites)));
    bench.stop().await;
}

#[tokio::test]
async fn an_open_list_hears_what_changed_in_it() {
    let mut bench = Bench::new(1, |mailbox| {
        mailbox.page = 50;
        mailbox.fill("f-inbox", 10);
        mailbox.fill("f-archive", 1);
    })
    .await;
    let account = bench.account(0);
    bench.synced(account).await;
    let inbox = bench.folder(account, "f-inbox").await;
    let list = bench.open_list(folder_view(inbox));
    let opened = bench.list().await;
    assert_eq!(
        opened,
        ListUpdate {
            list,
            state: ListState {
                rows: 10,
                messages: 10,
                unread: 10,
                other_unread: None,
                loading: false,
            },
            change: ListChange::Everything,
            conversations: Vec::new(),
        }
    );
    bench.synced(account).await;
    bench
        .refresh_after(|mailbox| {
            mailbox.add_message("new", "f-inbox", 60);
            mailbox.read("f-inbox-0004", true);
            mailbox.delete("f-inbox-0005");
        })
        .await;
    let changed = bench.named().await;
    assert_eq!(update_of(&changed.change), (1, 1, 1));
    assert_eq!((changed.state.rows, changed.state.unread), (10, 9));
    assert_eq!(bench.ids(list).await[0], "new");
    bench.synced(account).await;
    // A move into another folder: the message is gone from this list, whichever folder is read
    // first; one within other folders is not told.
    bench
        .refresh_after(|mailbox| {
            mailbox.move_message("f-inbox-0006", "f-archive");
        })
        .await;
    let moved = bench.named().await;
    assert_eq!(moved.state.rows, 9);
    assert_ne!(
        update_of(&moved.change),
        (0, 0, 0),
        "a row went, and it is said which"
    );
    bench.synced(account).await;
    bench
        .refresh_after(|mailbox| {
            mailbox.move_message("f-archive-0000", "f-sent");
        })
        .await;
    bench.synced(account).await;
    let lists = bench
        .heard
        .iter()
        .filter(|event| matches!(event, MailEvent::ListChanged(_)))
        .count();
    assert_eq!(lists, 0);
    // A closed list is not told of anything, and closing another one changes nothing.
    bench.send(MailCommand::CloseList { list: ListId(99) });
    assert_eq!(bench.ids(list).await.len(), 9);
    bench.send(MailCommand::CloseList { list });
    assert_eq!(
        bench.window(list, WindowStart::Offset(0), 5).await,
        Err(WindowProblem::ListClosed)
    );
    bench.stop().await;
}

#[tokio::test]
async fn windows_are_always_answered() {
    let mut bench = Bench::new(1, |mailbox| mailbox.fill("f-inbox", 7)).await;
    let account = bench.account(0);
    bench.synced(account).await;
    let inbox = bench.folder(account, "f-inbox").await;
    let list = bench.open_list(folder_view(inbox));
    let window = bench.window(list, WindowStart::Offset(2), 3).await.unwrap();
    assert_eq!(window.rows.len(), 3);
    assert!(window.more_before && window.more_after);
    let after = WindowStart::After(window.rows[2].key.clone());
    // More rows than a window holds are cut, not refused.
    let rest = bench
        .window(list, after.clone(), MAX_WINDOW * 5)
        .await
        .unwrap();
    assert_eq!(rest.rows.len(), 2);
    let mut by_subject = folder_view(inbox);
    by_subject.sort = SortBy::Subject;
    let other = bench.open_list(by_subject);
    assert_eq!(
        bench.window(other, after, 3).await,
        Err(WindowProblem::BadStart)
    );
    // The list it replaced is closed.
    assert_eq!(
        bench.window(list, WindowStart::Offset(0), 3).await,
        Err(WindowProblem::ListClosed)
    );
    // The database is gone.
    bench.store.clone().close().await.unwrap();
    let failed = bench.window(other, WindowStart::Offset(0), 3).await;
    assert!(matches!(failed, Err(WindowProblem::Storage { details }) if !details.is_empty()));
    let list = bench.open_list(folder_view(inbox));
    let closed = bench
        .until(|event| matches!(event, MailEvent::ListClosed { .. }))
        .await;
    assert!(
        matches!(closed, MailEvent::ListClosed { list: which, reason: ListClosed::Storage { .. } }
            if which == list)
    );
    bench.stop().await;
}

#[tokio::test]
async fn lists_of_favourites_filters_and_tabs_hear_of_their_messages_only() {
    let mut bench = Bench::new(1, |mailbox| {
        mailbox.fill("f-inbox", 4);
        mailbox.fill("f-sent", 2);
        mailbox.messages.get_mut("f-inbox-0000").unwrap().focused = false;
        mailbox.messages.get_mut("f-inbox-0001").unwrap().focused = false;
        mailbox.read("f-inbox-0001", true);
        mailbox.flag("f-sent-0001", true);
    })
    .await;
    let account = bench.account(0);
    bench.synced(account).await;

    let mut focused = ListView::new(ListScope::AllInboxes);
    focused.focus = Some(Classification::Focused);
    bench.open_list(focused);
    let state = bench.list().await.state;
    assert_eq!((state.rows, state.messages, state.unread), (2, 4, 3));
    assert_eq!(state.other_unread, Some(1));

    let flagged = bench.open_list(ListView::new(ListScope::Flagged));
    let state = bench.list().await.state;
    assert_eq!((state.rows, state.messages, state.unread), (1, 1, 1));
    assert_eq!(bench.ids(flagged).await, ["f-sent-0001"]);

    let mut unread = ListView::new(ListScope::AllInboxes);
    unread.filter = ListFilter::Unread;
    unread.grouping = Grouping::Messages;
    bench.open_list(unread);
    assert_eq!(bench.list().await.state.rows, 3);
    bench.synced(account).await;
    // Sent mail does not concern the inboxes.
    bench
        .refresh_after(|mailbox| {
            mailbox.read("f-sent-0000", true);
        })
        .await;
    bench.synced(account).await;
    assert!(
        !bench
            .heard
            .iter()
            .any(|event| matches!(event, MailEvent::ListChanged(_)))
    );
    bench
        .refresh_after(|mailbox| {
            mailbox.read("f-inbox-0002", true);
        })
        .await;
    let changed = bench.named().await;
    assert_eq!(changed.state.rows, 2);
    assert_eq!(update_of(&changed.change), (0, 1, 0));

    let drafts = bench.open_list(ListView::new(ListScope::Drafts));
    assert_eq!(bench.list().await.state.rows, 0);
    bench
        .refresh_after(|mailbox| {
            mailbox.add_message("draft", "f-drafts", 9);
        })
        .await;
    assert_eq!(update_of(&bench.named().await.change), (1, 0, 0));
    assert_eq!(bench.ids(drafts).await, ["draft"]);
    bench.stop().await;
}

#[tokio::test]
async fn the_to_me_filter_is_read_again_when_the_addresses_are_known() {
    let fake = FakeGraph::start().await;
    {
        let mut mailbox = fake.mailbox();
        mailbox.addresses =
            json!({"mail": "me@example.com", "proxyAddresses": ["smtp:alias@example.com"]});
        mailbox.add_message("mine", "f-inbox", 1);
        mailbox.messages.get_mut("mine").unwrap().to = "alias@example.com".to_owned();
        // The addresses are asked for after the Inbox: refused at first.
        mailbox.fail("/me?", 1, error(400, "ErrorInvalidRequest"));
    }
    let graph = fake.config();
    let mut bench = Bench::with_graph(1, fake, graph).await;
    bench.synced(bench.account(0)).await;
    let mut view = ListView::new(ListScope::AllInboxes);
    view.filter = ListFilter::ToMe;
    let list = bench.open_list(view);
    let first = bench.list().await;
    assert_eq!((first.list, first.state.rows), (list, 0));
    // A new engine asks again.
    let id = bench.account(0);
    bench.mailboxes.send_replace(vec![(id, Tokens::default())]);
    let changed = loop {
        let update = bench.list().await;
        if update.state.rows > 0 {
            break update;
        }
    };
    assert_eq!(changed.change, ListChange::Everything);
    assert_eq!(bench.ids(list).await, ["mine"]);
    bench.stop().await;
}

#[tokio::test]
async fn a_list_of_a_folder_that_goes_is_closed() {
    let mut bench = Bench::new(1, |mailbox| mailbox.add_folder("f-short", "root")).await;
    let account = bench.account(0);
    bench.synced(account).await;
    let short = bench.folder(account, "f-short").await;
    let list = bench.open_list(folder_view(short));
    bench.list().await;
    bench
        .refresh_after(|mailbox| {
            mailbox.remove_folder("f-short");
        })
        .await;
    let gone = MailEvent::ListClosed {
        list,
        reason: ListClosed::FolderGone,
    };
    bench.until(|event| *event == gone).await;
    // Opening it again is answered the same way.
    let list = bench.open_list(folder_view(short));
    let gone = MailEvent::ListClosed {
        list,
        reason: ListClosed::FolderGone,
    };
    bench.until(|event| *event == gone).await;
    bench.stop().await;
}

#[tokio::test]
async fn a_removed_account_stops_and_undo_starts_it_again() {
    let mut bench = Bench::new(2, |mailbox| {
        mailbox.fill("f-inbox", 30);
        mailbox.delay = Duration::from_millis(5);
    })
    .await;
    let boxes = bench.mailboxes.borrow().clone();
    let (staying, leaving) = (boxes[0].0, boxes[1].0);
    // In the middle of the first sync.
    bench
        .until(|event| {
            matches!(event, MailEvent::Folders(tree)
                if tree.account == leaving && !tree.rows.is_empty())
        })
        .await;
    let inbox = bench.folder(leaving, "f-inbox").await;
    let list = bench.open_list(folder_view(inbox));
    bench.list().await;
    bench
        .store
        .set_removal_pending(leaving, true)
        .await
        .unwrap();
    bench.mailboxes.send_replace(vec![boxes[0].clone()]);
    bench
        .until(|event| matches!(event, MailEvent::ListClosed { list: which, .. } if *which == list))
        .await;
    // The other one goes on (or is up to date already).
    let closed = bench.heard.len();
    bench.synced(staying).await;
    for event in &bench.heard[closed..] {
        let about = match event {
            MailEvent::Folders(tree) => tree.account,
            MailEvent::Sync(sync) => sync.account,
            _ => continue,
        };
        assert_eq!(about, staying, "nothing of the removed account is told");
    }
    let stored = bench.store.list_count(folder_view(inbox)).await.unwrap();
    // Its folder cannot be opened while it is hidden.
    let hidden = bench.open_list(folder_view(inbox));
    bench
        .until(
            |event| matches!(event, MailEvent::ListClosed { list: which, .. } if *which == hidden),
        )
        .await;
    assert_eq!(
        bench.store.list_count(folder_view(inbox)).await.unwrap(),
        stored,
        "its engine has stopped"
    );
    // Undo: it goes on from there, to the end.
    bench
        .store
        .set_removal_pending(leaving, false)
        .await
        .unwrap();
    bench.heard.clear();
    bench.mailboxes.send_replace(boxes);
    bench.synced(leaving).await;
    assert_eq!(
        bench.store.list_count(folder_view(inbox)).await.unwrap(),
        30
    );
    bench.stop().await;
}

#[tokio::test]
async fn a_refused_sign_in_is_reported_and_a_new_one_goes_on() {
    let mut bench = Bench::new(1, |mailbox| {
        mailbox.fail(
            "/mailFolders/delta",
            1,
            error(401, "InvalidAuthenticationToken").insert_header(
                "WWW-Authenticate",
                "Bearer error=\"insufficient_claims\", claims=\"e30=\"",
            ),
        );
    })
    .await;
    let account = bench.account(0);
    bench
        .until(|event| {
            matches!(event, MailEvent::Sync(sync)
                if sync.status.activity == Activity::NeedsSignIn)
        })
        .await;
    let old = bench.mailboxes.borrow()[0].1.clone();
    assert_eq!(*old.refused.lock().unwrap(), [Some("e30=".to_owned())]);
    let new = Tokens::default();
    bench.mailboxes.send_replace(vec![(account, new.clone())]);
    bench.synced(account).await;
    assert!(new.refused.lock().unwrap().is_empty());
    bench.stop().await;
}

#[tokio::test]
async fn a_failing_account_does_not_hold_up_another() {
    let mut bench = Bench::new(1, |_| {}).await;
    bench.synced(bench.account(0)).await;
    let mut boxes = bench.mailboxes.borrow().clone();
    let locked = Tokens::default();
    *locked.source.problem.lock().unwrap() = Some(TokenProblem::KeyringLocked);
    let second = account(&bench.store, 2).await;
    let third = account(&bench.store, 3).await;
    boxes.push((second, locked));
    boxes.push((third, Tokens::default()));
    bench.mailboxes.send_replace(boxes);
    bench
        .until(|event| {
            matches!(event, MailEvent::Sync(sync) if sync.account == second
                && matches!(sync.status.activity, Activity::Problem { .. }))
        })
        .await;
    bench.synced(third).await;
    bench.stop().await;
}

#[tokio::test]
async fn a_long_first_sync_does_not_flood_the_interface() {
    let mut bench = Bench::new(1, |mailbox| {
        mailbox.page = 5;
        mailbox.fill("f-inbox", 1_500);
    })
    .await;
    let account = bench.account(0);
    bench
        .until(|event| matches!(event, MailEvent::Folders(tree) if !tree.rows.is_empty()))
        .await;
    let inbox = bench.folder(account, "f-inbox").await;
    let list = bench.open_list(folder_view(inbox));
    let first = bench.list().await;
    assert!(first.state.loading);
    bench.heard.clear();
    let begun = Instant::now();
    bench.synced(account).await;
    let quarters = usize::try_from(begun.elapsed().as_millis() / 250).unwrap();
    let pages = bench.fake.mailbox().asked("f-inbox/messages");
    assert!(pages >= 300);
    for (kind, told) in ["Mail::Folders", "Mail::ListChanged", "Mail::Sync"].map(|kind| {
        let told = bench.heard.iter().filter(|event| event.kind() == kind);
        (kind, told.count())
    }) {
        assert!(
            (1..=quarters + 3).contains(&told),
            "{told} {kind} events for {pages} pages in {quarters} quarter seconds"
        );
    }
    // The last word is the whole truth.
    let end = bench
        .heard
        .iter()
        .filter_map(|event| match event {
            MailEvent::ListChanged(update) => Some(update.state),
            _ => None,
        })
        .next_back()
        .unwrap();
    assert_eq!((end.rows, end.messages, end.loading), (1_500, 1_500, false));
    assert_eq!(bench.ids(list).await[0], "f-inbox-1499");
    bench.stop().await;
}

#[tokio::test]
async fn stopping_in_the_middle_of_a_request_is_quick_and_what_is_stored_is_shown_next_time() {
    let mut bench = Bench::new(1, |mailbox| mailbox.fill("f-inbox", 9)).await;
    let account = bench.account(0);
    bench.synced(account).await;
    bench
        .refresh_after(|mailbox| {
            mailbox.delay = Duration::from_secs(15);
        })
        .await;
    bench
        .until(|event| {
            matches!(event, MailEvent::Sync(sync) if sync.status.activity == Activity::Syncing)
        })
        .await;
    let Bench {
        fake,
        mailboxes,
        dir,
        inputs,
        hub,
        store,
        ..
    } = bench;
    let (reply, done) = oneshot::channel();
    inputs.send(Input::Shutdown(reply)).unwrap();
    tokio::time::timeout(Duration::from_secs(2), done)
        .await
        .expect("stopped at once")
        .unwrap();
    hub.await.unwrap();
    store.close().await.unwrap();

    // The server answers nothing, and the mail is there all the same.
    let store = Store::open(dir.path()).await.unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    let network = watch::Sender::new(Connectivity::Offline);
    let opened = super::open(
        MailConfig::default().with_graph(fake.config()),
        super::clients::Clients::new(fake.config(), store.clone()),
        super::News::default(),
        store,
        mailboxes.subscribe(),
        network.subscribe(),
        EventSink::new(tx),
    );
    let hub = tokio::spawn(opened.run);
    let mut events = Events::new(rx);
    let first = tokio::time::timeout(PATIENCE, events.recv()).await.unwrap();
    assert!(matches!(first, Some(Event::Mail(MailEvent::Folders(tree)))
        if tree.rows[0].total == 9 && tree.rows[0].loaded));
    // Nobody can tell it anything any more: it ends by itself.
    drop(opened.inputs);
    tokio::time::timeout(PATIENCE, hub).await.unwrap().unwrap();
}

/// The reading pane reads again whatever the sync wrote, also when no list is open.
#[tokio::test]
async fn the_reading_hub_hears_that_stored_messages_changed() {
    let fake = FakeGraph::start().await;
    fake.mailbox().add_message("one", "f-inbox", 1);
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).await.unwrap();
    let mailboxes = watch::Sender::new(vec![(account(&store, 1).await, Tokens::default())]);
    let network = watch::Sender::new(Connectivity::Unknown);
    let (reading, mut heard) = mpsc::unbounded_channel();
    let opened = super::open(
        MailConfig::default().with_graph(fake.config()),
        super::clients::Clients::new(fake.config(), store.clone()),
        super::News {
            reading: Some(reading),
            ..super::News::default()
        },
        store,
        mailboxes.subscribe(),
        network.subscribe(),
        EventSink::new(mpsc::unbounded_channel().0),
    );
    let hub = tokio::spawn(opened.run);
    let news = tokio::time::timeout(PATIENCE, heard.recv()).await.unwrap();
    assert!(matches!(news, Some(crate::reading::Input::Changed)));
    drop(opened.inputs);
    tokio::time::timeout(PATIENCE, hub).await.unwrap().unwrap();
}

impl Bench {
    async fn favourites(&mut self) -> Favourites {
        match self
            .until(|event| matches!(event, MailEvent::Favourites(_)))
            .await
        {
            MailEvent::Favourites(favourites) => favourites,
            _ => unreachable!(),
        }
    }

    async fn tree(&mut self) -> AccountFolders {
        match self
            .until(|event| matches!(event, MailEvent::Folders(_)))
            .await
        {
            MailEvent::Folders(tree) => tree,
            _ => unreachable!(),
        }
    }

    async fn conversation(
        &mut self,
        list: ListId,
        conversation: &ConversationKey,
        start: WindowStart,
        limit: usize,
    ) -> Result<ConversationWindow, WindowProblem> {
        self.send(MailCommand::RequestConversation {
            list,
            request: 78,
            conversation: conversation.clone(),
            start,
            limit,
        });
        match self
            .until(|event| matches!(event, MailEvent::Conversation(_)))
            .await
        {
            MailEvent::Conversation(answer) => {
                assert_eq!((answer.list, answer.request), (list, 78));
                assert_eq!(&answer.conversation, conversation);
                answer.result
            }
            _ => unreachable!(),
        }
    }
}

fn server_ids(window: &ConversationWindow) -> Vec<&str> {
    let ids = window.rows.iter().map(|row| row.message.server_id.as_str());
    ids.collect()
}

#[tokio::test]
async fn a_conversation_opens_in_the_list_and_is_named_when_it_changes() {
    let join = |mailbox: &mut fake::State, id: &str| {
        mailbox.messages.get_mut(id).unwrap().conversation = "talk".to_owned();
    };
    let mut bench = Bench::new(1, |mailbox| {
        for (n, id) in ["one", "two", "three"].into_iter().enumerate() {
            mailbox.add_message(id, "f-inbox", 10 + u32::try_from(n).unwrap());
            join(mailbox, id);
        }
        mailbox.add_message("alone", "f-inbox", 5);
        mailbox.add_message("elsewhere", "f-archive", 20);
        join(mailbox, "elsewhere");
        mailbox.read("two", true);
    })
    .await;
    let account = bench.account(0);
    bench.synced(account).await;
    let inbox = bench.folder(account, "f-inbox").await;
    let list = bench.open_list(folder_view(inbox));
    let top = WindowStart::Offset(0);
    let rows = bench.window(list, top.clone(), 10).await.unwrap().rows;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].conversation.as_ref().unwrap().count, 3);
    let talk = ConversationKey {
        place: rows[0].message.folder.into(),
        conversation: rows[0].message.conversation.clone().unwrap(),
    };
    let all = bench
        .conversation(list, &talk, top.clone(), MAX_WINDOW + 1)
        .await
        .unwrap();
    assert_eq!(server_ids(&all), ["three", "two", "one"]);
    let after = WindowStart::After(all.rows[0].key.clone());
    let part = bench.conversation(list, &talk, after, 1).await.unwrap();
    assert_eq!(server_ids(&part), ["two"]);
    assert!(part.more_before && part.more_after);

    // What comes in names its conversation; what goes names the message.
    bench
        .refresh_after(|mailbox| {
            mailbox.add_message("four", "f-inbox", 30);
            join(mailbox, "four");
        })
        .await;
    let update = bench.named().await;
    assert_eq!(update_of(&update.change), (1, 0, 0));
    assert_eq!(update.conversations, std::slice::from_ref(&talk));
    bench.synced(account).await;
    bench.refresh_after(|mailbox| mailbox.delete("one")).await;
    let update = bench.named().await;
    let one = all.rows[2].message.id;
    assert!(
        matches!(&update.change, ListChange::Messages { removed, .. } if *removed == [one]),
        "{update:?}"
    );
    assert_eq!(update.conversations, []);
    let now = bench
        .conversation(list, &talk, top.clone(), 10)
        .await
        .unwrap();
    assert_eq!(server_ids(&now), ["four", "three", "two"]);

    // Only what the filter lets through, oldest first when the list is.
    let unread = bench.open_list(ListView {
        filter: ListFilter::Unread,
        reversed: true,
        ..folder_view(inbox)
    });
    let now = bench.conversation(unread, &talk, top.clone(), 10).await;
    assert_eq!(server_ids(&now.unwrap()), ["three", "four"]);
    let closed = bench.conversation(list, &talk, top.clone(), 10).await;
    assert_eq!(closed.unwrap_err(), WindowProblem::ListClosed);

    // A list of messages opens none, and names none.
    let flat = bench.open_list(ListView {
        grouping: Grouping::Messages,
        ..folder_view(inbox)
    });
    let none = bench.conversation(flat, &talk, top, 10).await.unwrap();
    assert_eq!(none, ConversationWindow::default());
    bench.synced(account).await;
    bench
        .refresh_after(|mailbox| mailbox.read("two", false))
        .await;
    assert_eq!(bench.named().await.conversations, []);
    bench.stop().await;
}

#[tokio::test]
async fn favourite_folders_are_told_in_their_order_with_their_counts() {
    let mut bench = Bench::new(1, |mailbox| {
        mailbox.add_folder("f-a", "root");
        mailbox.add_folder("f-b", "root");
        mailbox.fill("f-a", 3);
    })
    .await;
    let account = bench.account(0);
    bench.synced(account).await;
    let (a, b) = (
        bench.folder(account, "f-a").await,
        bench.folder(account, "f-b").await,
    );
    let set = |bench: &Bench, folder, favourite| {
        bench.send(MailCommand::SetFavourite { folder, favourite });
    };
    set(&bench, b, true);
    let told = bench.favourites().await;
    assert_eq!(
        told.folders.iter().map(|one| one.id).collect::<Vec<_>>(),
        [b]
    );
    set(&bench, a, true);
    let told = bench.favourites().await;
    let seen: Vec<_> = told
        .folders
        .iter()
        .map(|one| {
            (
                one.id,
                one.account,
                one.name.as_str(),
                one.role,
                one.unread,
                one.total,
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            (b, account, "Folder f-b", FolderRole::Regular, 0, 0),
            (a, account, "Folder f-a", FolderRole::Regular, 3, 3),
        ]
    );
    bench.send(MailCommand::SwapFavourites { one: a, other: b });
    let told = bench.favourites().await;
    let order: Vec<_> = told.folders.iter().map(|one| one.id).collect();
    assert_eq!(order, [a, b]);
    bench.send(MailCommand::SwapFavourites { one: b, other: a });
    assert_eq!(bench.favourites().await.folders[0].id, b);
    // Its counts are the tree's.
    bench
        .refresh_after(|mailbox| mailbox.read("f-a-0000", true))
        .await;
    assert_eq!(bench.favourites().await.folders[1].unread, 2);
    bench.synced(account).await;
    // So is its name.
    bench
        .refresh_after(|mailbox| {
            mailbox.change_folder("f-a", |folder| folder.name = "Renamed".to_owned());
        })
        .await;
    assert_eq!(bench.favourites().await.folders[1].name.as_str(), "Renamed");
    bench.synced(account).await;

    // Hidden with its account, back with Undo, and gone with the folder.
    let boxes = bench.mailboxes.borrow().clone();
    bench.mailboxes.send_replace(Vec::new());
    assert_eq!(bench.favourites().await.folders, []);
    bench.mailboxes.send_replace(boxes);
    let mut back = bench.favourites().await;
    while back.folders.len() < 2 {
        back = bench.favourites().await;
    }
    bench.synced(account).await;
    bench
        .refresh_after(|mailbox| mailbox.remove_folder("f-b"))
        .await;
    let told = bench.favourites().await;
    assert_eq!(
        told.folders.iter().map(|one| one.id).collect::<Vec<_>>(),
        [a]
    );
    set(&bench, a, false);
    assert_eq!(bench.favourites().await.folders, []);
    // Nothing to do, and nothing to say.
    bench.synced(account).await;
    set(&bench, a, false);
    set(&bench, b, true);
    bench.quiet().await;
    bench.stop().await;
}

#[tokio::test]
async fn what_is_collapsed_is_told_and_kept() {
    let mut bench = Bench::new(1, |mailbox| mailbox.add_folder("f-under", "f-inbox")).await;
    let account = bench.account(0);
    bench.synced(account).await;
    let inbox = bench.folder(account, "f-inbox").await;
    let set = |bench: &Bench, row, collapsed| {
        bench.send(MailCommand::SetCollapsed { row, collapsed });
    };
    set(&bench, PaneRow::Folder(inbox), true);
    let tree = bench.tree().await;
    assert!(tree.rows[0].collapsed && !tree.collapsed);
    assert_eq!(
        tree.rows[1].name.as_str(),
        "Folder f-under",
        "it is told all the same"
    );
    set(&bench, PaneRow::Account(account), true);
    assert!(bench.tree().await.collapsed);
    set(&bench, PaneRow::Folder(inbox), false);
    let tree = bench.tree().await;
    assert!(!tree.rows[0].collapsed && tree.collapsed);
    // Rows that are not there, and the same again.
    set(
        &bench,
        PaneRow::Folder(FolderId::from_raw(999).unwrap()),
        true,
    );
    set(&bench, PaneRow::Account(AccountId::random()), true);
    set(&bench, PaneRow::Account(account), true);
    bench.quiet().await;
    let kept = bench.store.collapsed().await.unwrap();
    assert!(kept.accounts.contains(&account) && kept.folders.is_empty());
    bench.stop().await;
}

#[tokio::test]
async fn an_account_stops_sorting_into_focused_and_other() {
    let mut bench = Bench::new(1, |mailbox| mailbox.fill("f-inbox", 3)).await;
    let account = bench.account(0);
    bench.synced(account).await;
    let inbox = bench.folder(account, "f-inbox").await;
    let mut view = folder_view(inbox);
    view.focus = Some(Classification::Other);
    bench.open_list(view);
    assert_eq!(bench.list().await.state.rows, 0);
    let focused = |event: &MailEvent| matches!(event, MailEvent::Focused(_));
    bench.send(MailCommand::QueryFocused);
    assert_eq!(
        bench.until(focused).await,
        MailEvent::Focused(vec![(account, true)])
    );
    bench.send(MailCommand::SetFocused { account, on: false });
    assert_eq!(
        bench.until(focused).await,
        MailEvent::Focused(vec![(account, false)])
    );
    // The list's tabs follow what is told with the folders.
    let told = |event: &MailEvent| matches!(event, MailEvent::Folders(tree) if !tree.sorts_focused);
    bench.until(told).await;
    assert_eq!(
        bench.store.sorts_focused().await.unwrap(),
        [(account, false)]
    );
    // One that is gone changes nothing.
    let gone = AccountId::random();
    bench.send(MailCommand::SetFocused {
        account: gone,
        on: false,
    });
    assert_eq!(
        bench.until(focused).await,
        MailEvent::Focused(vec![(account, false)])
    );
    bench.stop().await;
}

/// The database fails: what cannot be kept is not shown as if it were, and nothing hangs.
#[tokio::test]
async fn a_pane_that_cannot_be_kept_stops_nothing() {
    let mut bench = Bench::new(1, |_| {}).await;
    let account = bench.account(0);
    bench.synced(account).await;
    let inbox = bench.folder(account, "f-inbox").await;
    let list = bench.open_list(folder_view(inbox));
    bench.list().await;
    bench.store.clone().close().await.unwrap();
    bench.send(MailCommand::SetFavourite {
        folder: inbox,
        favourite: true,
    });
    bench.send(MailCommand::SetCollapsed {
        row: PaneRow::Folder(inbox),
        collapsed: true,
    });
    let talk = ConversationKey {
        place: inbox.into(),
        conversation: "talk".parse().unwrap(),
    };
    let answer = bench
        .conversation(list, &talk, WindowStart::Offset(0), 5)
        .await;
    assert!(
        matches!(answer, Err(WindowProblem::Storage { .. })),
        "{answer:?}"
    );
    assert!(
        !bench
            .heard
            .iter()
            .any(|event| matches!(event, MailEvent::Favourites(told) if !told.folders.is_empty())),
    );
    bench.stop().await;
}

impl Bench {
    /// Another program's hand in the database: a table is gone for a while.
    fn rename_table(&self, from: &str, to: &str) {
        let database = rusqlite::Connection::open(self.dir.path().join("mail.db")).unwrap();
        database.busy_timeout(PATIENCE).unwrap();
        database
            .execute_batch(&format!("ALTER TABLE {from} RENAME TO {to}"))
            .unwrap();
    }
}

/// What could not be read is not forgotten: it is told as soon as it can be, without anything else
/// happening.
#[tokio::test]
async fn what_could_not_be_read_is_told_later() {
    let mut bench = Bench::new(1, |mailbox| mailbox.fill("f-inbox", 2)).await;
    let account = bench.account(0);
    bench.synced(account).await;
    for table in ["collapsed_accounts", "favourite_folders"] {
        bench.quiet().await;
        bench.heard.clear();
        bench.rename_table(table, "away");
        bench.send(MailCommand::Query);
        bench.synced(account).await;
        bench.rename_table("away", table);
        if table == "collapsed_accounts" {
            assert_eq!(bench.tree().await.rows[0].total, 2);
        } else {
            assert_eq!(bench.favourites().await.counts.all_inboxes_unread, 2);
        }
    }

    // The open list too, with what changed in it. Only the "To me" filter reads the addresses.
    let inbox = bench.folder(account, "f-inbox").await;
    let list = bench.open_list(ListView {
        filter: ListFilter::ToMe,
        ..folder_view(inbox)
    });
    bench.list().await;
    bench.rename_table("account_addresses", "away");
    bench
        .refresh_after(|mailbox| mailbox.add_message("new", "f-inbox", 9))
        .await;
    bench.synced(account).await;
    let is_list = |event: &MailEvent| matches!(event, MailEvent::ListChanged(_));
    assert!(!bench.heard.iter().any(is_list));
    bench.rename_table("away", "account_addresses");
    let update = bench.named().await;
    assert_eq!((update.list, update_of(&update.change)), (list, (1, 0, 0)));
    bench.stop().await;
}

#[tokio::test]
async fn new_mail_is_passed_on_and_a_first_load_is_not() {
    let fake = FakeGraph::start().await;
    fake.mailbox().fill("f-inbox", 5);
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).await.unwrap();
    let id = account(&store, 1).await;
    let mailboxes = watch::Sender::new(vec![(id, Tokens::default())]);
    let network = watch::Sender::new(Connectivity::Unknown);
    let (notify, mut heard) = mpsc::unbounded_channel();
    let (tx, rx) = mpsc::unbounded_channel();
    let opened = super::open(
        MailConfig::default()
            .with_graph(fake.config())
            .with_sync(on_demand()),
        super::clients::Clients::new(fake.config(), store.clone()),
        super::News {
            reading: None,
            notify: Some(notify),
            storage: None,
        },
        store.clone(),
        mailboxes.subscribe(),
        network.subscribe(),
        EventSink::new(tx),
    );
    let hub = tokio::spawn(opened.run);
    let mut events = Events::new(rx);
    let synced = |event: &Event| {
        matches!(event, Event::Mail(MailEvent::Sync(sync))
            if sync.status.activity == Activity::UpToDate)
    };
    let up_to_date = async |events: &mut Events| {
        while !synced(&events.recv().await.unwrap()) {}
    };
    tokio::time::timeout(PATIENCE, up_to_date(&mut events))
        .await
        .unwrap();
    let scope = ListScope::AllInboxes;
    let command = |command| opened.inputs.send(Input::Command(command)).unwrap();
    command(MailCommand::OpenList {
        list: ListId(1),
        view: ListView::new(scope),
    });
    fake.mailbox().add_message("new", "f-inbox", 900);
    command(MailCommand::Refresh);
    let (mut lists, mut changes) = (Vec::new(), 0);
    let came = loop {
        match tokio::time::timeout(PATIENCE, heard.recv())
            .await
            .unwrap()
            .unwrap()
        {
            crate::notify::Input::Came { account, messages } => break (account, messages),
            crate::notify::Input::List(list) => lists.push(list),
            crate::notify::Input::Changed => changes += 1,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(lists, [Some(scope)]);
    assert!(changes > 0);
    // The first thing that came is the new message: the five before it were the first load.
    assert_eq!((came.0, came.1.len()), (id, 1));
    let message = store.message(came.1[0]).await.unwrap().unwrap();
    assert_eq!(message.server_id.as_str(), "new");
    let (reply, done) = oneshot::channel();
    opened.inputs.send(Input::Shutdown(reply)).unwrap();
    done.await.unwrap();
    hub.await.unwrap();
}

/// The regular looks are an hour apart here: only being told brings it.
#[tokio::test]
async fn what_the_user_just_wrote_shows_in_its_folder() {
    let mut bench = Bench::new(2, |_| {}).await;
    let account = bench.account(0);
    bench.synced(account).await;
    bench.synced(bench.account(1)).await;
    let drafts = bench.folder(account, "f-drafts").await;
    let list = bench.open_list(folder_view(drafts));
    assert_eq!(bench.ids(list).await, [] as [String; 0]);
    // Opening it looks too: that is over first.
    let mut asked = 0;
    while asked != bench.fake.mailbox().requests.len() {
        asked = bench.fake.mailbox().requests.len();
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    bench.fake.mailbox().add_message("draft", "f-drafts", 7);
    let roles = &[FolderRole::Drafts];
    bench.inputs.send(Input::Wrote { account, roles }).unwrap();
    assert_eq!(update_of(&bench.named().await.change), (1, 0, 0));
    assert_eq!(bench.ids(list).await, ["draft"]);
    // One that left meanwhile has no engine.
    let account = bench.account(1);
    bench.mailboxes.send_modify(|boxes| boxes.truncate(1));
    bench.inputs.send(Input::Wrote { account, roles }).unwrap();
    bench.stop().await;
}

/// The regular looks are an hour apart here too.
#[tokio::test]
async fn old_mail_shows_in_its_folder_as_it_comes_in() {
    let mut bench = Bench::new(1, |_| {}).await;
    let account = bench.account(0);
    bench.synced(account).await;
    let drafts = bench.folder(account, "f-drafts").await;
    let list = bench.open_list(folder_view(drafts));
    assert_eq!(bench.ids(list).await, [] as [String; 0]);
    let mut asked = 0;
    while asked != bench.fake.mailbox().requests.len() {
        asked = bench.fake.mailbox().requests.len();
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    bench.fake.mailbox().add_message("old", "f-drafts", 7);
    let folders = vec!["f-drafts".parse().unwrap()];
    bench
        .inputs
        .send(Input::Imported { account, folders })
        .unwrap();
    assert_eq!(update_of(&bench.named().await.change), (1, 0, 0));
    assert_eq!(bench.ids(list).await, ["old"]);
    bench.stop().await;
}

#[tokio::test]
async fn what_the_writing_hub_hides_leaves_the_open_list_at_once() {
    let mut bench = Bench::new(1, |mailbox| mailbox.fill("f-drafts", 2)).await;
    let account = bench.account(0);
    bench.synced(account).await;
    let drafts = bench.folder(account, "f-drafts").await;
    let list = bench.open_list(folder_view(drafts));
    let ids = bench.ids(list).await;
    assert_eq!(ids.len(), 2);
    let draft = my_mail_store::NewDraft {
        account,
        key: "k".to_owned(),
        fields: "{}".to_owned(),
        body: String::new(),
        server: Some(my_mail_store::ServerCopy {
            id: ids[0].parse().unwrap(),
            seen_at: None,
            seen: None,
        }),
    };
    let draft = bench.store.add_draft(draft).await.unwrap();
    for (dropped, left) in [(true, 1), (false, 2)] {
        let touched = bench.store.drop_draft(draft, dropped).await.unwrap();
        bench.inputs.send(Input::Touched(touched)).unwrap();
        let (added, changed, removed) = update_of(&bench.named().await.change);
        assert_eq!(
            (added + changed, removed),
            if dropped { (0, 1) } else { (1, 0) }
        );
        assert_eq!(bench.ids(list).await.len(), left);
    }
    bench.stop().await;
}
