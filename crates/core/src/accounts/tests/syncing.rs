//! An account at a mail server and its mail: added by hand, then kept in sync by the engine, over TLS to servers on this computer.

use std::time::{Duration, Instant};

use my_mail_discover::Problem;
use my_mail_model::{AccountId, Encryption, FolderRole, ListScope, ListView, MailAction};
use my_mail_store::{Chosen, Losses, StoreError, WindowStart};
use my_mail_sync::{Activity, SyncConfig, SyncStatus};
use secrecy::ExposeSecret as _;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use super::adding::{ANN, World, by_hand, servers, typed};
use super::imap_server::{EVERYTHING, Fake, PASSWORD, Trick, mail};
use super::support::{Call, Door, PATIENCE};
use crate::accounts::{
    AddingCommand, AddingState, KeyringState, LocalProblem, ParentWindow, ServerFields,
    TypedServers,
};
use crate::event::{EventSink, Events};
use crate::mail::clients::Clients;
use crate::mail::{self, MailConfig, MailEvent, News};
use crate::{AccountSummary, Command, Event};

pub(super) const HERE: &str = "localhost";
const OTHER: &str = "127.0.0.1";

/// The mail hub beside the account manager.
pub(super) struct Hub {
    inputs: mpsc::UnboundedSender<mail::Input>,
    events: Events,
    task: JoinHandle<()>,
}

impl Hub {
    pub(super) fn over(world: &World) -> Self {
        let (sender, receiver) = mpsc::unbounded_channel();
        let mut sync = SyncConfig::default();
        // The regular looks are an hour apart: what comes sooner, the server or the user said.
        for every in [
            &mut sync.watched_every,
            &mut sync.folders_every,
            &mut sync.others_every,
        ] {
            *every = Duration::from_hours(1);
        }
        let config = MailConfig::default().with_sync(sync);
        let opened = mail::open(
            config.clone(),
            Clients::new(config.graph, world.bench.records.store.clone()),
            News::default(),
            world.bench.records.store.clone(),
            world.bench.shared.mailboxes(),
            world.bench.network.subscribe(),
            EventSink::new(sender),
        );
        Self {
            inputs: opened.inputs,
            events: Events::new(receiver),
            task: tokio::spawn(opened.run),
        }
    }

    /// Waits until the account's sync says something that `wanted` accepts.
    pub(super) async fn until(&mut self, account: AccountId, wanted: impl Fn(&SyncStatus) -> bool) {
        loop {
            let event = tokio::time::timeout(PATIENCE, self.events.recv()).await;
            if let Event::Mail(MailEvent::Sync(sync)) = event.expect("in time").unwrap()
                && sync.account == account
                && wanted(&sync.status)
            {
                return;
            }
        }
    }

    pub(super) async fn up_to_date(&mut self, account: AccountId) {
        self.until(account, |status| status.activity == Activity::UpToDate)
            .await;
    }

    pub(super) async fn stop(self) {
        let (reply, done) = oneshot::channel();
        self.inputs.send(mail::Input::Shutdown(reply)).unwrap();
        done.await.unwrap();
        self.task.await.unwrap();
    }
}

/// Puts `fake` behind TLS on a port of this computer.
pub(super) async fn put_up(world: &World, fake: &Fake) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let acceptor = world.internet.root.server(&["localhost", OTHER]);
    let fake = fake.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (acceptor, fake) = (acceptor.clone(), fake.clone());
            tokio::spawn(async move {
                if let Ok(stream) = acceptor.accept(stream).await {
                    fake.serve(stream).await;
                }
            });
        }
    });
    port
}

pub(super) fn at(port: u16) -> TypedServers {
    TypedServers {
        incoming: ServerFields {
            host: "localhost".to_owned(),
            port: port.to_string(),
            encryption: Encryption::Tls,
            user: ANN.to_owned(),
        },
        ..servers("localhost")
    }
}

pub(super) async fn add(world: &mut World, port: u16) -> AccountSummary {
    by_hand(world, ANN, at(port)).await;
    world.added().await.0
}

/// How many messages of the Inbox are on this computer.
async fn inbox(world: &World, account: AccountId) -> u32 {
    let store = &world.bench.records.store;
    let folders = store.folders(account).await.unwrap();
    let Some(inbox) = folders.iter().find(|one| one.role == FolderRole::Inbox) else {
        return 0;
    };
    let counts = store.account_counts(account).await.unwrap();
    let mut counts = counts.folders.iter();
    counts.find(|one| one.folder == inbox.id).unwrap().total
}

pub(super) async fn until_inbox_has(world: &World, account: AccountId, count: u32) {
    let began = Instant::now();
    while inbox(world, account).await != count {
        assert!(began.elapsed() < PATIENCE, "the mail did not come");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn an_account_that_was_just_added_gets_its_mail() {
    let mut world = World::new().await;
    let fake = Fake::with_mails(EVERYTHING, 3);
    let port = put_up(&world, &fake).await;
    let mut hub = Hub::over(&world);
    let account = add(&mut world, port).await.id;
    hub.up_to_date(account).await;
    until_inbox_has(&world, account, 3).await;
    // The server says by itself that something came.
    let began = Instant::now();
    while fake.count("IDLE") == 0 {
        assert!(began.elapsed() < PATIENCE, "nobody listens");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    fake.inbox(|inbox| inbox.add(&mail(4)));
    fake.tell("* 4 EXISTS");
    until_inbox_has(&world, account, 4).await;
    // The keyring gave nothing: the password was just typed.
    hub.stop().await;

    // After a restart it is read from there, and what the server can do is known before it is asked.
    let store = &world.bench.records.store;
    let can = store.capabilities(account).await.unwrap();
    world.restart().await;
    let kept = world.bench.records.store.capabilities(account).await;
    assert_eq!(kept.unwrap(), can);
    fake.inbox(|inbox| inbox.add(&mail(5)));
    let mut hub = Hub::over(&world);
    hub.up_to_date(account).await;
    until_inbox_has(&world, account, 5).await;

    // Removed, it is left alone.
    world.bench.send(Command::RemoveAccount { account });
    assert_eq!(world.bench.list().await.len(), 0);
    let began = Instant::now();
    while fake.state().connections > 0 {
        assert!(began.elapsed() < PATIENCE, "it stays connected");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    hub.stop().await;
}

/// The clients of mail servers write down in the store what they begin: a server without `MOVE` copied a message, the answer was lost, my-mail
/// ended, and the user wants the message somewhere else by the next start. It is there once.
#[tokio::test]
async fn a_move_that_was_cut_off_leaves_one_message() {
    let mut world = World::new().await;
    let fake = Fake::with_mails("IMAP4rev1 UIDPLUS", 1);
    let port = put_up(&world, &fake).await;
    let mut hub = Hub::over(&world);
    let account = add(&mut world, port).await.id;
    hub.up_to_date(account).await;
    until_inbox_has(&world, account, 1).await;
    hub.stop().await;
    let store = world.bench.records.store.clone();
    let folders = store.folders(account).await.unwrap();
    let id = |role| folders.iter().find(|one| one.role == role).unwrap().id;
    let view = ListView::new(ListScope::Folder(id(FolderRole::Inbox)));
    let window = store.list_window(view, WindowStart::Offset(0), 10).await;
    let one = window.unwrap().rows[0].message.id;
    let wish = async |role| {
        let action = MailAction::MoveTo(id(role));
        let chosen = Chosen::Messages(vec![one]);
        store.act(chosen, action).await.unwrap();
    };

    wish(FolderRole::Archive).await;
    fake.trick("UID COPY", Trick::DoAndGo);
    let hub = Hub::over(&world);
    let began = Instant::now();
    while !fake.state().is_down {
        assert!(began.elapsed() < PATIENCE, "nothing is copied");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    wish(FolderRole::DeletedItems).await;
    hub.stop().await;
    let counts =
        || ["INBOX", "Archive", "Trash"].map(|name| fake.folder(name, |one| one.mails.len()));
    assert_eq!(counts(), [1, 1, 0]);

    fake.state().is_down = false;
    let hub = Hub::over(&world);
    let began = Instant::now();
    while store.waiting_steps().await.unwrap() > 0 {
        assert!(began.elapsed() < PATIENCE, "it waits, at {:?}", counts());
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(counts(), [0, 0, 1]);
    assert_eq!(store.take_failures().await.unwrap(), []);
    hub.stop().await;
}

#[tokio::test]
async fn a_password_that_works_no_longer_is_tried_once() {
    let mut world = World::new().await;
    let fake = Fake::with_mails(EVERYTHING, 1);
    let port = put_up(&world, &fake).await;
    let account = add(&mut world, port).await.id;
    fake.state().password = "changed at the provider".to_owned();
    let before = fake.state().sign_ins;
    let mut hub = Hub::over(&world);
    hub.until(account, |status| status.activity == Activity::NeedsSignIn)
        .await;
    let list = world.bench.list().await;
    assert!(list[0].needs_sign_in);
    // Every further try would bring the account closer to being locked.
    world
        .bench
        .network
        .send_replace(my_mail_sync::Connectivity::Offline);
    world
        .bench
        .network
        .send_replace(my_mail_sync::Connectivity::Online);
    world.bench.quiet().await;
    assert_eq!(fake.state().sign_ins, before + 1);
    hub.stop().await;
}

#[tokio::test]
async fn a_locked_keyring_holds_the_mail_until_it_is_open() {
    let mut world = World::new().await;
    let fake = Fake::with_mails(EVERYTHING, 2);
    let port = put_up(&world, &fake).await;
    let account = add(&mut world, port).await.id;
    world.bench.vault.set_door(Door::Locked);
    world.restart().await;
    let before = fake.state().sign_ins;
    let mut hub = Hub::over(&world);
    assert_eq!(world.bench.keyring().await, KeyringState::Locked);
    assert_eq!(fake.state().sign_ins, before);
    world.bench.vault.set_door(Door::Open);
    world.bench.send(Command::UnlockKeyring);
    while world.bench.keyring().await != KeyringState::Open {}
    hub.up_to_date(account).await;
    until_inbox_has(&world, account, 2).await;
    hub.stop().await;
}

/// The card of an account that is here.
pub(super) async fn servers_card(
    world: &mut World,
    account: AccountId,
) -> (ServerFields, ServerFields) {
    world.press(AddingCommand::ChangeServers { account });
    match world.state().await {
        AddingState::ByHand {
            incoming,
            outgoing,
            changes: Some(changes),
            ..
        } => {
            assert_eq!(changes.id, account);
            (incoming, outgoing)
        }
        other => panic!("expected the servers, got {other:?}"),
    }
}

/// The next card that isn't about how far a check or saving is.
pub(super) async fn end(world: &mut World) -> AddingState {
    loop {
        match world.bench.next().await {
            Event::Adding(AddingState::Checking { .. } | AddingState::Saving)
            | Event::Accounts(_)
            | Event::Status(_)
            | Event::Keyring(_) => {}
            Event::Adding(state) => {
                world.saw(&state);
                return state;
            }
            other => panic!("expected a card, got {other:?}"),
        }
    }
}

#[tokio::test]
async fn a_new_password_starts_the_mail_again() {
    let mut world = World::new().await;
    let fake = Fake::with_mails(EVERYTHING, 1);
    let port = put_up(&world, &fake).await;
    let mut hub = Hub::over(&world);
    let account = add(&mut world, port).await.id;
    hub.up_to_date(account).await;
    hub.stop().await;
    let mut smtp = world.smtp.clone();
    smtp.password = "new at the provider";
    world.internet.mail(587, smtp).await;
    world.restart().await;
    fake.state().password = "new at the provider".to_owned();
    fake.inbox(|inbox| inbox.add(&mail(2)));
    let mut hub = Hub::over(&world);
    hub.until(account, |status| status.activity == Activity::NeedsSignIn)
        .await;
    assert!(world.bench.list().await[0].needs_sign_in);

    world.bench.send(Command::SignInAgain {
        attempt: crate::SignInAttempt::default(),
        account,
        window: ParentWindow::none(),
    });
    let AddingState::Password(card) = world.state().await else {
        panic!("expected the password");
    };
    assert_eq!(card.address, ANN);
    assert_eq!(card.renews.unwrap().id, account);
    assert_eq!(card.confirm, None);

    // A wrong one changes nothing, and the field is there again.
    world.type_password("not this one");
    let AddingState::Failed(failure) = end(&mut world).await else {
        panic!("expected a failure");
    };
    assert_eq!(failure.incoming.unwrap().problem, Problem::WrongPassword);
    assert!(!failure.keeps_password);
    assert_eq!(kept(&world).await, [(HERE.to_owned(), PASSWORD.to_owned())]);
    world.press(AddingCommand::TryAgain);
    assert!(matches!(world.state().await, AddingState::Password(_)));

    // The same password was typed for both servers once, so the new one is for both.
    world.type_password("new at the provider");
    let AddingState::Renewed {
        account: renewed, ..
    } = end(&mut world).await
    else {
        panic!("expected the account");
    };
    assert_eq!(renewed.id, account);
    assert!(!renewed.needs_sign_in);
    let new = (HERE.to_owned(), "new at the provider".to_owned());
    assert_eq!(kept(&world).await, [new]);
    hub.up_to_date(account).await;
    until_inbox_has(&world, account, 2).await;
    hub.stop().await;
}

/// The incoming server and the password of every account at a mail server, and that the keyring has nothing else.
pub(super) async fn kept(world: &World) -> Vec<(String, String)> {
    let mut all = Vec::new();
    for account in world.bench.rows().await {
        let servers = world.bench.records.store.mail_servers(account.id).await;
        let servers = servers.unwrap().unwrap();
        let secret = world.bench.vault.secret(&account.identity).unwrap();
        assert!(secret.fits(&servers) && !secret.is_unsettled());
        let password = secret.for_incoming(servers.incoming()).unwrap();
        let password = password.expose_secret().to_owned();
        all.push((servers.incoming().host().to_owned(), password));
    }
    assert_eq!(world.bench.vault.secrets(), all.len());
    all
}

/// What a task that was begun for the account holds until it is done.
pub(super) fn work_of(world: &World, account: AccountId) -> impl Sized + use<> {
    let mailboxes = world.bench.shared.mailboxes().borrow().clone();
    let mine = mailboxes.into_iter().find(|(id, _)| *id == account);
    mine.unwrap().1
}

pub(super) async fn port_of(world: &World, account: AccountId) -> u16 {
    let servers = world.bench.records.store.mail_servers(account).await;
    servers.unwrap().unwrap().incoming().port()
}

/// The other mailbox: at another name of this computer.
pub(super) fn other(port: u16) -> TypedServers {
    let mut servers = at(port);
    servers.incoming.host = OTHER.to_owned();
    servers
}

#[tokio::test]
async fn a_page_of_the_old_server_does_not_land_in_the_new_mailbox() {
    let mut world = World::new().await;
    let old = Fake::with_mails(EVERYTHING, 3);
    let new = Fake::with_mails(EVERYTHING, 2);
    let (old_port, new_port) = (put_up(&world, &old).await, put_up(&world, &new).await);
    let mut hub = Hub::over(&world);
    let account = add(&mut world, old_port).await.id;
    hub.up_to_date(account).await;
    until_inbox_has(&world, account, 3).await;

    // A page is on its way, and will be for a while.
    let began = Instant::now();
    while old.count("IDLE") == 0 {
        assert!(began.elapsed() < PATIENCE, "nobody listens");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let before = old.count("FETCH");
    old.trick("FETCH", Trick::Late(Duration::from_millis(400)));
    old.inbox(|inbox| inbox.add(&mail(4)));
    old.tell("* 4 EXISTS");
    while old.count("FETCH") == before {
        assert!(began.elapsed() < PATIENCE, "nobody asks for it");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    // And somebody else has begun something with the old server too.
    let work = work_of(&world, account);
    let (incoming, outgoing) = servers_card(&mut world, account).await;
    assert_eq!(incoming, at(old_port).incoming);
    assert_eq!(outgoing, at(old_port).outgoing);
    world.press(AddingCommand::UseServers(Box::new(other(new_port))));
    assert_eq!(world.checked().await, AddingState::Saving);
    // Longer than the page needs: as long as one is at work, nothing is changed.
    tokio::time::sleep(Duration::from_millis(600)).await;
    world.bench.quiet().await;
    assert_eq!(port_of(&world, account).await, old_port);
    // The account stays: nobody closes its windows or gives its drafts to another.
    assert!(!world.bench.rows().await[0].removal_pending);
    let mailboxes = world.bench.shared.mailboxes();
    assert_eq!(mailboxes.borrow().len(), 1);

    drop(work);
    let state = end(&mut world).await;
    let AddingState::ServersChanged {
        account: changed,
        is_other_mailbox,
    } = state
    else {
        panic!("expected the change, got {state:?}");
    };
    assert_eq!(changed.id, account);
    assert!(is_other_mailbox);
    assert_eq!(port_of(&world, account).await, new_port);
    let asked = old.state().commands.len();
    until_inbox_has(&world, account, 2).await;
    hub.up_to_date(account).await;
    assert_eq!(inbox(&world, account).await, 2);
    assert_eq!(old.state().commands.len(), asked);
    let there = (OTHER.to_owned(), PASSWORD.to_owned());
    assert_eq!(kept(&world).await, [there]);
    while old.state().connections > 0 {
        assert!(began.elapsed() < PATIENCE, "it stays connected");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    hub.stop().await;
}

#[tokio::test]
async fn the_same_mailbox_at_another_port_keeps_its_mail_and_its_password() {
    let mut world = World::new().await;
    let old = Fake::with_mails(EVERYTHING, 3);
    let (old_port, new_port) = (put_up(&world, &old).await, put_up(&world, &old).await);
    let mut hub = Hub::over(&world);
    let account = add(&mut world, old_port).await.id;
    hub.up_to_date(account).await;

    // Elsewhere an empty field is no password: a name typed wrong doesn't get the one there is.
    servers_card(&mut world, account).await;
    let mut empty = at(new_port);
    empty.password = typed("");
    empty.outgoing_password = Some(typed(""));
    let mut elsewhere = empty.clone();
    elsewhere.incoming.host = "mail.example.com".to_owned();
    world.press(AddingCommand::UseServers(Box::new(elsewhere)));
    let AddingState::BadServers { incoming, outgoing } = world.state().await else {
        panic!("expected the fields");
    };
    assert!(incoming.password && !incoming.host);
    assert!(outgoing.is_empty());

    world.press(AddingCommand::UseServers(Box::new(empty)));
    let state = end(&mut world).await;
    assert!(
        matches!(
            &state,
            AddingState::ServersChanged {
                is_other_mailbox: false,
                ..
            }
        ),
        "{state:?}"
    );
    assert_eq!(port_of(&world, account).await, new_port);
    assert_eq!(inbox(&world, account).await, 3);
    hub.up_to_date(account).await;
    assert_eq!(kept(&world).await, [(HERE.to_owned(), PASSWORD.to_owned())]);
    hub.stop().await;
}

#[tokio::test]
async fn what_would_be_lost_is_asked_about_first() {
    let mut world = World::new().await;
    let old = Fake::with_mails(EVERYTHING, 3);
    let new = Fake::with_mails(EVERYTHING, 2);
    let (old_port, new_port) = (put_up(&world, &old).await, put_up(&world, &new).await);
    let mut hub = Hub::over(&world);
    let account = add(&mut world, old_port).await.id;
    hub.up_to_date(account).await;
    let losses = Losses {
        changes: 2,
        ..Losses::default()
    };
    let refuse = |world: &World| {
        let error = StoreError::MailboxNotDone {
            id: account,
            losses,
        };
        world.bench.records.fail(Call::ChangeServers, error);
    };
    let ask = async |world: &mut World| {
        refuse(world);
        servers_card(world, account).await;
        world.press(AddingCommand::UseServers(Box::new(other(new_port))));
        match end(world).await {
            AddingState::WouldLose {
                account: asked,
                losses: said,
            } => {
                assert_eq!(asked.id, account);
                assert_eq!(said, losses);
            }
            other => panic!("expected the question, got {other:?}"),
        }
    };
    // Everything is as it was, and goes on.
    ask(&mut world).await;
    let ann = (HERE.to_owned(), PASSWORD.to_owned());
    assert_eq!(kept(&world).await, [ann]);
    old.inbox(|inbox| inbox.add(&mail(4)));
    until_inbox_has(&world, account, 4).await;
    world.press(AddingCommand::Cancel);
    assert_eq!(world.state().await, AddingState::Idle);
    world.press(AddingCommand::ChangeAnyway);
    world.bench.quiet().await;
    assert_eq!(port_of(&world, account).await, old_port);

    ask(&mut world).await;
    // Only the user's word allows it.
    assert_eq!(world.bench.records.allowed(), [false, false]);
    world.press(AddingCommand::ChangeAnyway);
    let state = end(&mut world).await;
    assert!(
        matches!(
            &state,
            AddingState::ServersChanged {
                is_other_mailbox: true,
                ..
            }
        ),
        "{state:?}"
    );
    assert_eq!(world.bench.records.allowed(), [false, false, true]);
    until_inbox_has(&world, account, 2).await;
    hub.stop().await;
}

#[tokio::test]
async fn servers_that_can_not_be_changed_stay() {
    let mut world = World::new().await;
    let old = Fake::with_mails(EVERYTHING, 1);
    let new = Fake::with_mails(EVERYTHING, 2);
    let (old_port, new_port) = (put_up(&world, &old).await, put_up(&world, &new).await);
    let mut hub = Hub::over(&world);
    let account = add(&mut world, old_port).await.id;
    hub.up_to_date(account).await;
    let ann = [(HERE.to_owned(), PASSWORD.to_owned())];

    // The database fails.
    world
        .bench
        .records
        .fail(Call::ChangeServers, StoreError::Closed);
    servers_card(&mut world, account).await;
    world.press(AddingCommand::UseServers(Box::new(other(new_port))));
    let state = end(&mut world).await;
    let storage = LocalProblem::Storage;
    assert!(
        matches!(&state, AddingState::Local { problem, .. } if *problem == storage),
        "{state:?}"
    );
    assert_eq!(kept(&world).await, ann);

    // The keyring is locked: it waits, and the account goes on meanwhile.
    servers_card(&mut world, account).await;
    world.bench.vault.set_door(Door::Locked);
    world.press(AddingCommand::UseServers(Box::new(other(new_port))));
    assert_eq!(end(&mut world).await, AddingState::KeyringLocked);
    old.inbox(|inbox| inbox.add(&mail(2)));
    until_inbox_has(&world, account, 2).await;
    world.press(AddingCommand::Cancel);
    assert_eq!(end(&mut world).await, AddingState::Idle);
    world.bench.vault.set_door(Door::Open);

    // The old work doesn't end.
    let limit = Duration::from_millis(100);
    world.bench.shared.work_ends_within.set(limit).unwrap();
    let work = work_of(&world, account);
    servers_card(&mut world, account).await;
    world.press(AddingCommand::UseServers(Box::new(other(new_port))));
    let state = end(&mut world).await;
    let AddingState::Local { details, .. } = &state else {
        panic!("expected the reason, got {state:?}");
    };
    assert!(details.contains("did not end in time"), "{details}");
    drop(work);
    assert_eq!(port_of(&world, account).await, old_port);
    assert_eq!(kept(&world).await, ann);
    old.inbox(|inbox| inbox.add(&mail(3)));
    until_inbox_has(&world, account, 3).await;

    // Every connection there will be has signed in: the one that listens for news, and the one that looked at the other folders.
    // One on its way has its password already, and would sign in after the refusal.
    hub.stop().await;
    let listened = old.count("IDLE");
    let mut hub = Hub::over(&world);
    hub.up_to_date(account).await;
    let began = Instant::now();
    while old.count("IDLE") == listened {
        assert!(began.elapsed() < PATIENCE, "nobody listens");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    // A password that was refused isn't tried again because of a change that didn't work out.
    world.bench.shared.tokens(account).unwrap().refused(None);
    assert!(world.bench.list().await[0].needs_sign_in);
    let sign_ins = old.state().sign_ins;
    world
        .bench
        .records
        .fail(Call::ChangeServers, StoreError::Closed);
    servers_card(&mut world, account).await;
    world.press(AddingCommand::UseServers(Box::new(other(new_port))));
    assert!(matches!(end(&mut world).await, AddingState::Local { .. }));
    world.bench.quiet().await;
    assert!(world.bench.shared.tokens(account).unwrap().needs_sign_in());
    assert_eq!(old.state().sign_ins, sign_ins);
    hub.stop().await;
}

#[tokio::test]
async fn a_change_goes_on_while_its_card_is_closed_or_the_account_removed() {
    let mut world = World::new().await;
    let old = Fake::with_mails(EVERYTHING, 1);
    let new = Fake::with_mails(EVERYTHING, 2);
    let (old_port, new_port) = (put_up(&world, &old).await, put_up(&world, &new).await);
    let account = add(&mut world, old_port).await.id;
    let change = async |world: &mut World, port| {
        let work = work_of(world, account);
        servers_card(world, account).await;
        world.press(AddingCommand::UseServers(Box::new(other(port))));
        assert_eq!(world.checked().await, AddingState::Saving);
        work
    };
    // Closed and opened again: it shows how it goes.
    let work = change(&mut world, new_port).await;
    world.press(AddingCommand::Cancel);
    assert_eq!(world.state().await, AddingState::Idle);
    world.press(AddingCommand::ChangeServers { account });
    assert_eq!(world.state().await, AddingState::Saving);
    // Removed and brought back: still nobody works for it.
    world.bench.send(Command::RemoveAccount { account });
    while !matches!(world.bench.next().await, Event::AccountRemoved(_)) {}
    assert!(world.bench.shared.tokens(account).is_none());
    world.bench.send(Command::UndoRemoveAccount { account });
    while world.bench.rows().await[0].removal_pending
        || world.bench.shared.tokens(account).is_none()
    {
        tokio::task::yield_now().await;
    }
    assert!(world.bench.shared.tokens(account).unwrap().is_paused());
    drop(work);
    loop {
        match world.bench.next().await {
            Event::Adding(AddingState::ServersChanged { .. }) => break,
            Event::Accounts(_) | Event::Status(_) | Event::AccountRemoved(_) => {}
            other => panic!("expected the change, got {other:?}"),
        }
    }
    assert_eq!(port_of(&world, account).await, new_port);

    // Removed for good, with the card open: it says so, and nothing is asked any more.
    servers_card(&mut world, account).await;
    world.bench.send(Command::RemoveAccount { account });
    loop {
        match world.bench.next().await {
            Event::Adding(state) => {
                assert_eq!(state, AddingState::AccountGone);
                break;
            }
            Event::Accounts(_) | Event::Status(_) | Event::AccountRemoved(_) => {}
            other => panic!("expected the card, got {other:?}"),
        }
    }
    world.press(AddingCommand::NewPassword { account });
    assert_eq!(world.state().await, AddingState::AccountGone);
}

#[tokio::test]
async fn servers_of_another_account_are_not_taken() {
    let mut world = World::new().await;
    let fake = Fake::with_mails(EVERYTHING, 1);
    let port = put_up(&world, &fake).await;
    let account = add(&mut world, port).await.id;
    by_hand(&mut world, "bo@example.org", other(port)).await;
    let bo = world.added().await.0;
    servers_card(&mut world, account).await;
    world.press(AddingCommand::UseServers(Box::new(other(port))));
    let already = end(&mut world).await;
    let AddingState::AlreadyAdded { existing } = already else {
        panic!("expected the other account, got {already:?}");
    };
    assert_eq!(existing.id, bo.id);
    let password = PASSWORD.to_owned();
    let both = [
        (HERE.to_owned(), password.clone()),
        (OTHER.to_owned(), password),
    ];
    assert_eq!(kept(&world).await, both);
}
