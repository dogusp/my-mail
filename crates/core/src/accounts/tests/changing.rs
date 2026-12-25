//! One account has one change at a time, and a password goes only to the server it was given for: when two changes meet, when
//! my-mail is stopped between the keyring and the database, and when the keyring is locked.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use my_mail_auth::AccountSecret;
use my_mail_model::{
    AccountId, AppRegistration, DavOrigin, DavServer, DavServers, DisplayName, Identity,
    MailServer, MailServers, MailboxLogin, NewAccount,
};
use my_mail_provider::post::Next;
use my_mail_store::{Store, StoreError};
use my_mail_sync::Activity;
use secrecy::{ExposeSecret as _, SecretString};

use super::adding::{ANN, World, by_hand, typed};
use super::imap_server::{EVERYTHING, Fake, PASSWORD};
use super::support::{Bench, Call, Door, FakeVault, Op, PATIENCE, Person, failed};
use super::syncing::{
    HERE, Hub, add, at, end, kept, other, port_of, put_up, servers_card, work_of,
};
use crate::accounts::ports::{Records, Vault as _};
use crate::accounts::tokens::TokenService;
use crate::accounts::{AddingCommand, AddingState, LocalProblem, TypedServers};
use crate::mail::Mailbox as _;
use crate::{Command, Event};

const NEW: &str = "for the new server alone";
const NONE: [Identity; 0] = [];
/// Another address with the same mailbox, so that the check gets to the mailbox.
const ALIAS: &str = "info@example.org";

/// The other mailbox, with its own password.
fn to_new(port: u16) -> TypedServers {
    TypedServers {
        password: typed(NEW),
        ..other(port)
    }
}

/// The next event about a card is "already in my-mail".
async fn already_added(world: &mut World, account: AccountId) {
    let AddingState::AlreadyAdded { existing } = end(world).await else {
        panic!("expected the account that is here");
    };
    assert_eq!(existing.id, account);
}

async fn cancel(world: &mut World) {
    world.press(AddingCommand::Cancel);
    assert_eq!(end(world).await, AddingState::Idle);
}

async fn servers_of(world: &World, account: AccountId) -> MailServers {
    let servers = world.bench.records.store.mail_servers(account).await;
    servers.unwrap().unwrap()
}

async fn secret_of(world: &World, account: AccountId) -> AccountSecret {
    let identity = servers_of(world, account).await.mailbox().into();
    world.bench.vault.secret(&identity).unwrap()
}

pub(super) async fn until(what: &str, is_so: impl AsyncFn() -> bool) {
    let began = Instant::now();
    while !is_so().await {
        assert!(began.elapsed() < PATIENCE, "{what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn an_account_added_again_while_its_servers_change_stays_paused() {
    let mut world = World::new().await;
    let old = Fake::with_mails(EVERYTHING, 1);
    let new = Fake::with_mails(EVERYTHING, 2);
    new.state().password = NEW.to_owned();
    let (old_port, new_port) = (put_up(&world, &old).await, put_up(&world, &new).await);
    let account = add(&mut world, old_port).await.id;
    let work = work_of(&world, account);
    servers_card(&mut world, account).await;
    world.press(AddingCommand::UseServers(Box::new(to_new(new_port))));
    assert_eq!(world.checked().await, AddingState::Saving);
    cancel(&mut world).await;

    by_hand(&mut world, ALIAS, at(old_port)).await;
    already_added(&mut world, account).await;
    let is_paused = |world: &World| world.bench.shared.tokens(account).unwrap().is_paused();
    assert!(is_paused(&world));
    // The same while the change is at the keyring.
    let gate = world.bench.vault.hold(Op::Save);
    drop(work);
    by_hand(&mut world, ALIAS, at(old_port)).await;
    already_added(&mut world, account).await;
    assert!(is_paused(&world));
    drop(gate);

    until("the change ends", async || {
        port_of(&world, account).await == new_port && !is_paused(&world)
    })
    .await;
    let tokens = world.bench.shared.tokens(account).unwrap();
    assert_eq!(tokens.password().await.unwrap().expose_secret(), NEW);
    let mut hub = Hub::over(&world);
    hub.up_to_date(account).await;
    hub.stop().await;
    assert_eq!(world.bench.vault.secrets(), 1);
}

#[tokio::test]
async fn a_new_password_saved_while_a_change_waits_is_the_one_that_counts() {
    let mut world = World::new().await;
    let old = Fake::with_mails(EVERYTHING, 1);
    let port = put_up(&world, &old).await;
    let account = add(&mut world, port).await.id;
    // The provider's password changes, and its card is closed while the keyring is slow.
    old.state().password = NEW.to_owned();
    let mut smtp = world.smtp.clone();
    smtp.password = NEW;
    world.internet.mail(587, smtp).await;
    world.restart().await;
    let gate = world.bench.vault.hold(Op::Save);
    world.press(AddingCommand::NewPassword { account });
    assert!(matches!(end(&mut world).await, AddingState::Password(_)));
    world.type_password(NEW);
    assert_eq!(world.checked().await, AddingState::Saving);
    cancel(&mut world).await;

    let work = work_of(&world, account);
    let refused = StoreError::Closed;
    world.bench.records.fail(Call::ChangeServers, refused);
    servers_card(&mut world, account).await;
    let mut servers = at(port);
    servers.password = typed(NEW);
    servers.incoming.port = put_up(&world, &old).await.to_string();
    servers.outgoing_password = Some(typed(NEW));
    world.press(AddingCommand::UseServers(Box::new(servers)));
    assert_eq!(world.checked().await, AddingState::Saving);
    drop(gate);
    let vault = world.bench.vault.clone();
    let identity = servers_of(&world, account).await.mailbox().into();
    let was = servers_of(&world, account).await;
    until("the password is saved", async || {
        let secret = vault.secret(&identity).unwrap();
        let password = secret.for_incoming(was.incoming());
        password.is_some_and(|one| one.expose_secret() == NEW)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    // The account didn't go back to work because of it.
    assert!(world.bench.shared.tokens(account).unwrap().is_paused());
    drop(work);
    assert!(matches!(end(&mut world).await, AddingState::Local { .. }));
    // As the change didn't work out, it goes on with the new password, also while the keyring is locked.
    world.bench.vault.set_door(Door::Locked);
    let tokens = world.bench.shared.tokens(account).unwrap();
    assert_eq!(tokens.password().await.unwrap().expose_secret(), NEW);
}

#[tokio::test]
async fn a_password_for_another_server_is_never_sent() {
    let mut world = World::new().await;
    let fake = Fake::with_mails(EVERYTHING, 1);
    let port = put_up(&world, &fake).await;
    let account = add(&mut world, port).await.id;
    let servers = servers_of(&world, account).await;
    // However it came there.
    let elsewhere = MailServers::new(
        servers.outgoing().clone(),
        servers.incoming().clone(),
        servers.origin(),
    );
    let wrong = AccountSecret::of_mail(&elsewhere, PASSWORD.into(), None);
    let identity = servers.mailbox().into();
    world.bench.vault.has_again([(identity, wrong)].into());
    world.restart().await;
    let before = fake.state().sign_ins;
    let mut hub = Hub::over(&world);
    hub.until(account, |status| status.activity == Activity::NeedsSignIn)
        .await;
    assert!(world.bench.list().await[0].needs_sign_in);
    assert_eq!(fake.state().sign_ins, before);
    hub.stop().await;
}

/// Changes the servers as `wanted`, and gives what the keyring held between its write and the database's.
async fn halfway(
    world: &mut World,
    account: AccountId,
    wanted: TypedServers,
    is_refused: bool,
) -> HashMap<Identity, AccountSecret> {
    let gate = world.bench.records.hold_change();
    if is_refused {
        let error = StoreError::Closed;
        world.bench.records.fail(Call::ChangeServers, error);
    }
    let before = world.bench.records.allowed().len();
    servers_card(world, account).await;
    world.press(AddingCommand::UseServers(Box::new(wanted)));
    assert_eq!(world.checked().await, AddingState::Saving);
    let records = world.bench.records.clone();
    until("the database is asked", async || {
        records.allowed().len() > before
    })
    .await;
    let everything = world.bench.vault.everything();
    drop(gate);
    let state = end(world).await;
    if is_refused {
        assert!(matches!(state, AddingState::Local { .. }), "{state:?}");
    } else {
        assert!(
            matches!(state, AddingState::ServersChanged { .. }),
            "{state:?}"
        );
    }
    everything
}

/// The entries the database says are to go.
async fn to_go(world: &World) -> Vec<Identity> {
    let store = &world.bench.records.store;
    store.entries_to_remove().await.unwrap()
}

/// As if my-mail had been stopped when the keyring held this: what no account has then is noted ([`halfway`] is past that by now).
async fn as_it_was(world: &World, everything: HashMap<Identity, AccountSecret>) {
    let rows = world.bench.rows().await;
    let store = &world.bench.records.store;
    for entry in everything.keys() {
        if !rows.iter().any(|row| row.identity == *entry) {
            store.note_entry_to_remove(entry.clone()).await.unwrap();
        }
    }
    world.bench.vault.has_again(everything);
}

/// Starts again with what the keyring held then, and waits until it is in order.
async fn starts_with(
    world: &mut World,
    account: AccountId,
    everything: HashMap<Identity, AccountSecret>,
) {
    as_it_was(world, everything).await;
    world.restart().await;
    let mut hub = Hub::over(world);
    hub.up_to_date(account).await;
    until("the change is settled", async || {
        world.bench.vault.secrets() == 1
            && !secret_of(world, account).await.is_unsettled()
            && to_go(world).await.is_empty()
    })
    .await;
    hub.stop().await;
}

#[tokio::test]
async fn stopped_in_the_middle_each_outgoing_server_has_its_own_password() {
    for is_refused in [true, false] {
        let mut world = World::new().await;
        let fake = Fake::with_mails(EVERYTHING, 1);
        let port = put_up(&world, &fake).await;
        let mut smtp = world.smtp.clone();
        smtp.password = NEW;
        world.internet.mail(2525, smtp).await;
        world.restart().await;
        let account = add(&mut world, port).await.id;
        let mut wanted = at(port);
        wanted.outgoing.port = "2525".to_owned();
        wanted.outgoing_password = Some(typed(NEW));
        let everything = halfway(&mut world, account, wanted, is_refused).await;
        let expected = if is_refused { PASSWORD } else { NEW };
        let outgoing = async |world: &World| {
            let servers = servers_of(world, account).await;
            let secret = secret_of(world, account).await;
            assert!(secret.fits(&servers) && !secret.is_unsettled());
            let password = secret.for_outgoing(servers.outgoing()).unwrap();
            password.expose_secret().to_owned()
        };
        assert_eq!(outgoing(&world).await, expected);
        starts_with(&mut world, account, everything).await;
        assert_eq!(outgoing(&world).await, expected);
        assert_eq!(kept(&world).await, [(HERE.to_owned(), PASSWORD.to_owned())]);
    }
}

#[tokio::test]
async fn stopped_in_the_middle_no_password_of_other_servers_stays() {
    for is_refused in [true, false] {
        let mut world = World::new().await;
        let old = Fake::with_mails(EVERYTHING, 1);
        let new = Fake::with_mails(EVERYTHING, 2);
        new.state().password = NEW.to_owned();
        let (old_port, new_port) = (put_up(&world, &old).await, put_up(&world, &new).await);
        let account = add(&mut world, old_port).await.id;
        let everything = halfway(&mut world, account, to_new(new_port), is_refused).await;
        assert_eq!(everything.len(), 2);
        let now = kept(&world).await;
        let password = if is_refused { PASSWORD } else { NEW };
        assert_eq!(now.len(), 1);
        assert_eq!(now[0].1, password);
        starts_with(&mut world, account, everything).await;
        assert_eq!(kept(&world).await, now);
        let last = if is_refused { &new } else { &old };
        assert_eq!(
            last.state().sign_ins,
            1,
            "only while it was checked or added"
        );
    }
}

#[tokio::test]
async fn a_change_that_cannot_be_settled_yet_works_and_waits() {
    let mut world = World::new().await;
    let fake = Fake::with_mails(EVERYTHING, 1);
    let new = Fake::with_mails(EVERYTHING, 2);
    let (port, new_port) = (put_up(&world, &fake).await, put_up(&world, &new).await);
    let account = add(&mut world, port).await.id;
    let everything = halfway(&mut world, account, other(new_port), true).await;
    as_it_was(&world, everything).await;
    world.bench.vault.fail(Op::Delete, failed());
    world.restart().await;
    let mut hub = Hub::over(&world);
    hub.up_to_date(account).await;
    hub.stop().await;
    world.bench.quiet().await;
    assert_eq!(world.bench.vault.secrets(), 2);
    // The next card is right as well, and the next start tries again.
    world.press(AddingCommand::NewPassword { account });
    assert!(matches!(end(&mut world).await, AddingState::Password(_)));
    let everything = world.bench.vault.everything();
    starts_with(&mut world, account, everything).await;
}

fn calendars() -> DavServer {
    DavServer::new("https://dav.example.org/", "ann", DavOrigin::Typed).unwrap()
}

/// The password for calendars of an account, which no card asks for.
fn put_calendar(world: &World, secret: AccountSecret, servers: &MailServers) {
    let own = Some(SecretString::from("calendar"));
    let secret = secret.with_dav(&DavServers::default(), &calendars(), own);
    let identity = servers.mailbox().into();
    world.bench.vault.has_again([(identity, secret)].into());
}

#[tokio::test]
async fn a_locked_keyring_is_opened_before_the_card_and_loses_nothing() {
    let mut world = World::new().await;
    let fake = Fake::with_mails(EVERYTHING, 1);
    let port = put_up(&world, &fake).await;
    let account = add(&mut world, port).await.id;
    let servers = servers_of(&world, account).await;
    let vault = world.bench.vault.clone();
    put_calendar(&world, secret_of(&world, account).await, &servers);
    vault.set_door(Door::Locked);
    world.press(AddingCommand::NewPassword { account });
    assert_eq!(end(&mut world).await, AddingState::KeyringLocked);
    world.press(AddingCommand::Continue);
    assert_eq!(end(&mut world).await, AddingState::KeyringLocked);
    assert_eq!(vault.windows(), 2);
    vault.will_answer(true);
    world.press(AddingCommand::Continue);
    assert!(matches!(end(&mut world).await, AddingState::Password(_)));

    // Locked again before it is saved, and what came meanwhile counts too.
    let calendar = |secret: AccountSecret| {
        let password = secret.for_dav(&calendars()).unwrap();
        password.expose_secret().to_owned()
    };
    vault.set_door(Door::Locked);
    world.type_password(PASSWORD);
    assert_eq!(end(&mut world).await, AddingState::KeyringLocked);
    vault.will_answer(true);
    world.press(AddingCommand::Continue);
    let state = end(&mut world).await;
    assert!(matches!(state, AddingState::Renewed { .. }), "{state:?}");
    assert_eq!(calendar(secret_of(&world, account).await), "calendar");

    // It goes along to other servers.
    let new = Fake::with_mails(EVERYTHING, 1);
    let new_port = put_up(&world, &new).await;
    servers_card(&mut world, account).await;
    world.press(AddingCommand::UseServers(Box::new(other(new_port))));
    let state = end(&mut world).await;
    assert!(
        matches!(state, AddingState::ServersChanged { .. }),
        "{state:?}"
    );
    assert_eq!(calendar(secret_of(&world, account).await), "calendar");
}

/// Calendars that had the mail's password keep that one, which is one of their own once the mail is at another server.
#[tokio::test]
async fn calendars_with_the_mails_password_have_their_own_after_the_mail_moved() {
    let mut world = World::new().await;
    let (old, new) = (
        Fake::with_mails(EVERYTHING, 1),
        Fake::with_mails(EVERYTHING, 1),
    );
    let old_port = put_up(&world, &old).await;
    let new_port = put_up(&world, &new).await;
    let account = add(&mut world, old_port).await.id;
    let store = world.bench.records.store.clone();
    let servers = DavServers {
        calendars: Some(calendars()),
        ..DavServers::default()
    };
    store
        .set_dav_servers(account, servers, false)
        .await
        .unwrap();
    let secret = secret_of(&world, account).await;
    let secret = secret.with_dav(&DavServers::default(), &calendars(), None);
    let identity = servers_of(&world, account).await.mailbox().into();
    world.bench.vault.has_again([(identity, secret)].into());
    let has_own = async || {
        let servers = store.dav_servers(account).await.unwrap();
        servers.calendars.unwrap().own_password()
    };
    assert!(!has_own().await);
    servers_card(&mut world, account).await;
    world.press(AddingCommand::UseServers(Box::new(other(new_port))));
    let state = end(&mut world).await;
    assert!(
        matches!(state, AddingState::ServersChanged { .. }),
        "{state:?}"
    );
    assert!(has_own().await);
    assert!(
        secret_of(&world, account)
            .await
            .for_dav(&calendars())
            .is_some()
    );
}

#[tokio::test]
async fn a_calendar_password_that_came_while_the_card_was_open_stays() {
    let mut world = World::new().await;
    let fake = Fake::with_mails(EVERYTHING, 1);
    let port = put_up(&world, &fake).await;
    let account = add(&mut world, port).await.id;
    world.press(AddingCommand::NewPassword { account });
    assert!(matches!(end(&mut world).await, AddingState::Password(_)));
    let servers = servers_of(&world, account).await;
    put_calendar(&world, secret_of(&world, account).await, &servers);
    world.type_password(PASSWORD);
    assert!(matches!(end(&mut world).await, AddingState::Renewed { .. }));
    assert!(
        secret_of(&world, account)
            .await
            .for_dav(&calendars())
            .is_some()
    );
}

#[tokio::test]
async fn a_card_that_cannot_open_says_why() {
    let mut world = World::new().await;
    let fake = Fake::with_mails(EVERYTHING, 1);
    let port = put_up(&world, &fake).await;
    let account = add(&mut world, port).await.id;
    let vault = world.bench.vault.clone();
    vault.fail(Op::Load, failed());
    world.press(AddingCommand::NewPassword { account });
    assert!(matches!(
        end(&mut world).await,
        AddingState::Local {
            problem: LocalProblem::KeyringUnread,
            ..
        }
    ));
    vault.set_door(Door::Missing);
    world.press(AddingCommand::ChangeServers { account });
    assert_eq!(end(&mut world).await, AddingState::NoKeyring);
    // Gone while it is waited for.
    vault.set_door(Door::Locked);
    world.press(AddingCommand::NewPassword { account });
    assert_eq!(end(&mut world).await, AddingState::KeyringLocked);
    world.bench.send(Command::RemoveAccount { account });
    loop {
        match world.bench.next().await {
            Event::Adding(state) => {
                assert_eq!(state, AddingState::AccountGone);
                break;
            }
            Event::Accounts(_) | Event::Status(_) | Event::AccountRemoved(_) => {}
            other => panic!("expected the end, got {other:?}"),
        }
    }
    // Given up while it is waited for: no card comes up later.
    world.bench.send(Command::UndoRemoveAccount { account });
    world.bench.list().await;
    world.bench.count(1).await;
    world.press(AddingCommand::NewPassword { account });
    assert_eq!(end(&mut world).await, AddingState::KeyringLocked);
    cancel(&mut world).await;
    vault.set_door(Door::Open);
    world.press(AddingCommand::Continue);
    world.bench.quiet().await;
}

#[tokio::test]
async fn outgoing_mail_keeps_its_own_password() {
    let mut world = World::new().await;
    let fake = Fake::with_mails(EVERYTHING, 1);
    let port = put_up(&world, &fake).await;
    let mut smtp = world.smtp.clone();
    smtp.password = NEW;
    world.internet.mail(587, smtp).await;
    world.restart().await;
    let mut servers = at(port);
    servers.outgoing_password = Some(typed(NEW));
    by_hand(&mut world, ANN, servers).await;
    let account = world.added().await.0.id;
    fake.state().password = "new at the provider".to_owned();
    world.press(AddingCommand::NewPassword { account });
    assert!(matches!(end(&mut world).await, AddingState::Password(_)));
    world.type_password("new at the provider");
    let state = end(&mut world).await;
    assert!(matches!(state, AddingState::Renewed { .. }), "{state:?}");
    let servers = servers_of(&world, account).await;
    let secret = secret_of(&world, account).await;
    let shown = |password: Option<&SecretString>| password.unwrap().expose_secret().to_owned();
    assert_eq!(
        shown(secret.for_incoming(servers.incoming())),
        "new at the provider"
    );
    assert_eq!(shown(secret.for_outgoing(servers.outgoing())), NEW);
}

/// An outgoing server at a port of its own, whose password can be changed.
async fn outgoing_at(world: &World) -> (u16, Arc<Mutex<String>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let password = Arc::new(Mutex::new(PASSWORD.to_owned()));
    let (smtp, wanted) = (world.smtp.clone(), Arc::clone(&password));
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let mut smtp = smtp.clone();
            smtp.password = wanted.lock().unwrap().clone().leak();
            tokio::spawn(smtp.serve(stream));
        }
    });
    (port, password)
}

/// Signs in where the mails of the account leave, and says what is to be done when that is refused.
async fn signs_in(tokens: &TokenService<Arc<FakeVault>>) -> Result<(), Next> {
    let outlet = tokens.outgoing().unwrap();
    match outlet.connect().await {
        Ok(connection) => {
            connection.quit().await;
            Ok(())
        }
        Err(error) => Err(error.next()),
    }
}

#[tokio::test]
async fn mails_leave_with_the_password_for_sending() {
    let mut world = World::new().await;
    let fake = Fake::with_mails(EVERYTHING, 1);
    let port = put_up(&world, &fake).await;
    let (outgoing, wanted) = outgoing_at(&world).await;
    NEW.clone_into(&mut wanted.lock().unwrap());
    let mut servers = at(port);
    servers.outgoing.port = outgoing.to_string();
    servers.outgoing_password = Some(typed(NEW));
    by_hand(&mut world, ANN, servers).await;
    let account = world.added().await.0.id;
    let tokens = world.bench.tokens(account);
    assert_eq!(signs_in(&tokens).await, Ok(()));

    // Once it is refused there, reading goes on: no more is known than that nothing can leave.
    "another one".clone_into(&mut wanted.lock().unwrap());
    assert_eq!(signs_in(&tokens).await, Err(Next::SignIn));
    assert!(!tokens.needs_sign_in());
    tokens.retire();
    assert!(tokens.outgoing().is_none(), "the account is somewhere else");
}

/// An entry that was changed by hand, or written by another version, can lack it.
#[tokio::test]
async fn without_a_password_for_sending_only_sending_waits() {
    let mut world = World::new().await;
    let fake = Fake::with_mails(EVERYTHING, 1);
    let port = put_up(&world, &fake).await;
    let (outgoing, _) = outgoing_at(&world).await;
    let mut servers = at(port);
    servers.outgoing.port = outgoing.to_string();
    by_hand(&mut world, ANN, servers).await;
    let account = world.added().await.0.id;
    let servers = servers_of(&world, account).await;
    let another = MailServer::new(
        "smtp.example.com",
        servers.outgoing().port().try_into().unwrap(),
        servers.outgoing().encryption(),
        ANN,
    );
    let elsewhere = MailServers::new(
        servers.incoming().clone(),
        another.unwrap(),
        servers.origin(),
    );
    let secret = AccountSecret::of_mail(&elsewhere, SecretString::from(PASSWORD), None);
    let identity: Identity = servers.mailbox().into();
    let saved = world.bench.vault.save_secret(&identity, &secret).await;
    saved.unwrap();
    world.restart().await;
    let tokens = world.bench.tokens(account);
    let password = tokens.password().await.unwrap();
    assert_eq!(password.expose_secret(), PASSWORD);
    assert_eq!(signs_in(&tokens).await, Err(Next::SignIn));
    assert!(!tokens.needs_sign_in());
}

#[tokio::test]
async fn what_was_cancelled_is_not_held_for_later() {
    let mut world = World::new().await;
    let fake = Fake::with_mails(EVERYTHING, 1);
    let port = put_up(&world, &fake).await;
    let gate = world.bench.vault.hold(Op::Save);
    by_hand(&mut world, ANN, at(port)).await;
    assert_eq!(world.checked().await, AddingState::Saving);
    cancel(&mut world).await;
    world.bench.vault.set_door(Door::Locked);
    drop(gate);
    // However long it takes: the save has met the locked keyring, and what was written of the account is taken back.
    until("the save has ended", async || {
        world.bench.vault.windows() == 1 && world.bench.rows().await.is_empty()
    })
    .await;
    world.bench.vault.set_door(Door::Open);
    world.press(AddingCommand::Continue);
    world.bench.quiet().await;
    assert_eq!(world.bench.rows().await.len(), 0);
    assert_eq!(world.bench.vault.secrets(), 0);
}

#[tokio::test]
async fn a_password_for_servers_the_account_has_no_longer_is_not_saved() {
    let mut world = World::new().await;
    let fake = Fake::with_mails(EVERYTHING, 1);
    let port = put_up(&world, &fake).await;
    let account = add(&mut world, port).await.id;
    let before = servers_of(&world, account).await;
    world.press(AddingCommand::NewPassword { account });
    assert!(matches!(end(&mut world).await, AddingState::Password(_)));
    // Whoever did it: the card doesn't know.
    let moved = MailServers::new(
        before.incoming().clone(),
        before.incoming().clone(),
        before.origin(),
    );
    let records = &world.bench.records;
    Records::change_servers(records, account, moved, DavServers::default(), false)
        .await
        .unwrap();
    world.type_password(PASSWORD);
    let state = end(&mut world).await;
    let AddingState::Local { details, .. } = &state else {
        panic!("expected the reason, got {state:?}");
    };
    assert!(details.contains("changed meanwhile"), "{details}");
    assert!(secret_of(&world, account).await.fits(&before));
}

#[tokio::test]
async fn removing_takes_both_entries_of_a_change_that_did_not_end() {
    for is_refused in [true, false] {
        for is_locked in [true, false] {
            let mut world = World::new().await;
            let old = Fake::with_mails(EVERYTHING, 1);
            let new = Fake::with_mails(EVERYTHING, 2);
            new.state().password = NEW.to_owned();
            let (old_port, new_port) = (put_up(&world, &old).await, put_up(&world, &new).await);
            let account = add(&mut world, old_port).await.id;
            let everything = halfway(&mut world, account, to_new(new_port), is_refused).await;
            assert_eq!(everything.len(), 2);
            world.restart().await;
            // Past the look at the start, which would take one of them.
            world.bench.quiet().await;
            as_it_was(&world, everything).await;
            if is_locked {
                world.bench.vault.set_door(Door::Locked);
                world.bench.vault.will_answer(true);
            }
            world.bench.send(Command::RemoveAccount { account });
            world.bench.send(Command::FinishRemovingAccount { account });
            until("both are gone", async || {
                world.bench.vault.secrets() == 0 && to_go(&world).await.is_empty()
            })
            .await;
            let rows = async || world.bench.rows().await.is_empty();
            until("the row is gone", rows).await;
            assert_eq!(world.bench.vault.windows(), usize::from(is_locked));
        }
    }
}

#[tokio::test]
async fn an_entry_that_cannot_be_taken_keeps_the_removal_for_later() {
    let mut world = World::new().await;
    let old = Fake::with_mails(EVERYTHING, 1);
    let new = Fake::with_mails(EVERYTHING, 2);
    let (port, new_port) = (put_up(&world, &old).await, put_up(&world, &new).await);
    let account = add(&mut world, port).await.id;
    let everything = halfway(&mut world, account, other(new_port), true).await;
    world.restart().await;
    world.bench.quiet().await;
    as_it_was(&world, everything).await;
    world.bench.vault.fail(Op::Delete, failed());
    world.bench.send(Command::RemoveAccount { account });
    world.bench.send(Command::FinishRemovingAccount { account });
    let mut is_told = false;
    while !is_told {
        is_told = matches!(world.bench.next().await, Event::AccountsProblem(_));
    }
    assert_eq!(world.bench.vault.secrets(), 2);
    assert_eq!(world.bench.rows().await.len(), 1);
    world.restart().await;
    until("both are gone", async || {
        world.bench.vault.secrets() == 0 && to_go(&world).await.is_empty()
    })
    .await;
}

async fn identity_of(world: &World, account: AccountId) -> Identity {
    servers_of(world, account).await.mailbox().into()
}

/// An account at one mailbox, and the port of another mailbox that it can change to.
async fn with_another() -> (World, AccountId, u16, u16) {
    let mut world = World::new().await;
    let old = Fake::with_mails(EVERYTHING, 1);
    let new = Fake::with_mails(EVERYTHING, 2);
    let (port, new_port) = (put_up(&world, &old).await, put_up(&world, &new).await);
    let account = add(&mut world, port).await.id;
    (world, account, port, new_port)
}

/// The keyring's two entries of a change, and the database's note, at each moment my-mail can be stopped at.
#[tokio::test]
async fn stopped_at_every_step_only_the_entry_of_no_use_goes() {
    for is_changed in [false, true] {
        for has_the_other in [false, true] {
            let (mut world, account, _, new_port) = with_another().await;
            let first = identity_of(&world, account).await;
            let mut everything = halfway(&mut world, account, other(new_port), !is_changed).await;
            // Cleared up at once, where nothing stops it.
            assert_eq!(to_go(&world).await, NONE);
            assert_eq!(world.bench.vault.secrets(), 1);
            let mine = identity_of(&world, account).await;
            assert_eq!(mine == first, !is_changed);
            let gone = everything.keys().find(|one| **one != mine).unwrap().clone();
            if !has_the_other {
                // It is noted and not written yet, or deleted and still noted.
                everything.remove(&gone);
            }
            let store = world.bench.records.store.clone();
            store.note_entry_to_remove(gone.clone()).await.unwrap();
            drop(store);
            starts_with(&mut world, account, everything).await;
            assert!(world.bench.vault.secret(&gone).is_none());
            assert!(world.bench.vault.secret(&mine).is_some());
        }
    }
}

#[tokio::test]
async fn a_locked_keyring_keeps_what_has_to_go_until_it_is_opened() {
    let (mut world, account, _, new_port) = with_another().await;
    let everything = halfway(&mut world, account, other(new_port), false).await;
    as_it_was(&world, everything).await;
    let noted = to_go(&world).await;
    assert_eq!(noted.len(), 1);
    world.bench.vault.set_door(Door::Locked);
    world.restart().await;
    world.bench.quiet().await;
    assert_eq!(world.bench.vault.secrets(), 2);
    assert_eq!(to_go(&world).await, noted);
    world.bench.vault.will_answer(true);
    world.bench.send(Command::UnlockKeyring);
    until("it goes when the keyring is open", async || {
        world.bench.vault.secrets() == 1 && to_go(&world).await.is_empty()
    })
    .await;
    let mine = identity_of(&world, account).await;
    assert!(world.bench.vault.secret(&mine).is_some());
}

/// The note is older than the account that has the entry now.
#[tokio::test]
async fn an_entry_that_an_account_came_to_use_stays() {
    let (mut world, account, port, new_port) = with_another().await;
    let first = identity_of(&world, account).await;
    // The old one can't be deleted now, and then another account gets its servers.
    world.bench.vault.fail(Op::Delete, failed());
    halfway(&mut world, account, other(new_port), false).await;
    assert_eq!(to_go(&world).await, std::slice::from_ref(&first));
    by_hand(&mut world, "bea@example.org", at(port)).await;
    let second = world.added().await.0.id;
    assert_eq!(identity_of(&world, second).await, first);
    assert_eq!(to_go(&world).await, NONE);
    world.restart().await;
    world.bench.quiet().await;
    assert!(world.bench.vault.secret(&first).is_some());
    world.bench.send(Command::RemoveAccount { account });
    world.bench.send(Command::FinishRemovingAccount { account });
    until("the first account is gone", async || {
        world.bench.rows().await.len() == 1 && world.bench.vault.secrets() == 1
    })
    .await;
    assert!(world.bench.vault.secret(&first).is_some());
}

/// The note is gone once a new account has the entry. When its password can't be saved, the old one must not stay for ever.
#[tokio::test]
async fn an_entry_that_has_to_go_goes_when_adding_an_account_there_fails() {
    for is_delete_refused in [false, true] {
        let (mut world, account, port, new_port) = with_another().await;
        let first = identity_of(&world, account).await;
        world.bench.vault.fail(Op::Delete, failed());
        halfway(&mut world, account, other(new_port), false).await;
        assert_eq!(to_go(&world).await, std::slice::from_ref(&first));
        world.bench.vault.fail(Op::Save, failed());
        if is_delete_refused {
            world.bench.vault.fail(Op::Delete, failed());
        }
        by_hand(&mut world, "bea@example.org", at(port)).await;
        end(&mut world).await;
        world.press(AddingCommand::Cancel);
        assert_eq!(end(&mut world).await, AddingState::Idle);
        // What was refused stays with the hidden account, which the next start removes with its entry.
        let is_there = world.bench.vault.secret(&first).is_some();
        assert_eq!(is_there, is_delete_refused);
        world.restart().await;
        until("the old password is gone", async || {
            world.bench.vault.secret(&first).is_none() && world.bench.rows().await.len() == 1
        })
        .await;
        let mine = identity_of(&world, account).await;
        assert!(world.bench.vault.secret(&mine).is_some());
    }
}

/// An entry that nobody here noted may be another computer's: a failed adding leaves it alone.
#[tokio::test]
async fn an_entry_of_others_stays_when_adding_an_account_there_fails() {
    let (mut world, account, _, new_port) = with_another().await;
    let theirs = Identity::from(MailboxLogin::new("imap.example.net", "ann").unwrap());
    let mut everything = halfway(&mut world, account, other(new_port), true).await;
    let mine = identity_of(&world, account).await;
    let there = everything.keys().find(|one| **one != mine).unwrap().clone();
    everything.insert(theirs, AccountSecret::default());
    world.bench.vault.has_again(everything);
    world.bench.vault.fail(Op::Save, failed());
    by_hand(&mut world, "bea@example.org", other(new_port)).await;
    end(&mut world).await;
    assert_eq!(world.bench.vault.secrets(), 3);
    assert!(world.bench.vault.secret(&there).is_some());
}

/// The database is asked again before each deletion, and not once for all of them.
#[tokio::test]
async fn an_account_added_between_two_deletions_keeps_its_entry() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Arc::new(FakeVault::default());
    let store = Store::open(dir.path()).await.unwrap();
    let people = [Person::work(1), Person::work(2)];
    for person in &people {
        vault.put(person.key(), "FAKE-REFRESH-TOKEN-0");
        let entry = person.key().into();
        store.note_entry_to_remove(entry).await.unwrap();
    }
    store.close().await.unwrap();
    let deleting = vault.hold(Op::Delete);
    let bench = Bench::start_over(dir, vault, None).await;
    until("the first is being deleted", async || {
        bench.vault.calls().contains(&Op::Delete)
    })
    .await;
    let store = &bench.records.store;
    let noted = store.entries_to_remove().await.unwrap();
    let is_last = |person: &&Person| noted[1] == person.key();
    let person = people.iter().find(is_last).unwrap();
    let new = NewAccount::microsoft(
        person.key(),
        person.address().parse().unwrap(),
        DisplayName::new("Someone"),
        AppRegistration::MyMail,
    );
    store.add_account(new).await.unwrap();
    deleting.send(()).unwrap();
    // Quitting waits for what is under way.
    let (_dir, vault, _) = bench.stop().await;
    assert_eq!(vault.keys(), [person.key()]);
}

/// Another computer with the same keyring has that mailbox: a change here that comes to nothing must not take its sign-in away.
#[tokio::test]
async fn a_change_that_is_refused_puts_back_what_others_had_there() {
    let (mut world, account, _, new_port) = with_another().await;
    let mut everything = halfway(&mut world, account, other(new_port), true).await;
    let mine = identity_of(&world, account).await;
    let theirs = everything.keys().find(|one| **one != mine).unwrap().clone();
    let own = Some(SecretString::from("calendar"));
    let secret = everything.remove(&theirs).unwrap();
    let secret = secret.with_dav(&DavServers::default(), &calendars(), own);
    everything.insert(theirs.clone(), secret);
    world.bench.vault.has_again(everything);
    halfway(&mut world, account, other(new_port), true).await;
    world.restart().await;
    world.bench.quiet().await;
    let kept = world.bench.vault.secret(&theirs).unwrap();
    let password = kept.for_dav(&calendars()).unwrap();
    assert_eq!(password.expose_secret(), "calendar");
    assert_eq!(to_go(&world).await, NONE);
}

/// Nothing is written into the keyring that is not noted before.
#[tokio::test]
async fn without_a_note_the_keyring_is_not_written() {
    for call in [Call::EntriesToRemove, Call::NoteEntry] {
        let (mut world, account, port, new_port) = with_another().await;
        let before = world.bench.vault.calls().len();
        servers_card(&mut world, account).await;
        world.bench.records.fail(call, StoreError::Closed);
        world.press(AddingCommand::UseServers(Box::new(other(new_port))));
        assert_eq!(world.checked().await, AddingState::Saving);
        assert!(matches!(end(&mut world).await, AddingState::Local { .. }));
        let calls = world.bench.vault.calls();
        let writes = [Op::Save, Op::SaveQuietly, Op::Delete];
        assert!(!calls[before..].iter().any(|op| writes.contains(op)));
        assert_eq!(port_of(&world, account).await, port);
    }
}

#[tokio::test]
async fn an_entry_nobody_here_wrote_down_stays() {
    // It may be of a database that was put aside, or of another computer.
    for is_locked in [true, false] {
        let mut world = World::new().await;
        let fake = Fake::with_mails(EVERYTHING, 1);
        let port = put_up(&world, &fake).await;
        let account = add(&mut world, port).await.id;
        let mut everything = world.bench.vault.everything();
        let theirs = Identity::from(MailboxLogin::new("imap.example.net", "ann").unwrap());
        everything.insert(theirs.clone(), AccountSecret::default());
        world.bench.vault.has_again(everything);
        if is_locked {
            world.bench.vault.set_door(Door::Locked);
        }
        world.restart().await;
        world.bench.vault.set_door(Door::Open);
        let mut hub = Hub::over(&world);
        world.bench.send(Command::UnlockKeyring);
        hub.up_to_date(account).await;
        world.bench.quiet().await;
        hub.stop().await;
        world.restart().await;
        world.bench.quiet().await;
        assert!(world.bench.vault.secret(&theirs).is_some());
        assert_eq!(world.bench.vault.secrets(), 2);
        world.bench.send(Command::RemoveAccount { account });
        world.bench.send(Command::FinishRemovingAccount { account });
        until("ours is gone", async || world.bench.vault.secrets() == 1).await;
        assert!(world.bench.vault.secret(&theirs).is_some());
    }
}

/// "Cancel" of the card before comes late, while the account's servers are open. What it stops says so, or their card would stay open over nothing.
#[tokio::test]
async fn a_late_cancel_of_a_sign_in_closes_the_servers_card() {
    let old = Fake::with_mails(EVERYTHING, 1);
    let mut world = World::new().await;
    let port = put_up(&world, &old).await;
    let account = add(&mut world, port).await.id;
    servers_card(&mut world, account).await;
    world.bench.send(Command::CancelSignIn {
        attempt: crate::SignInAttempt::default(),
    });
    loop {
        match world.bench.next().await {
            Event::Adding(state) => {
                assert_eq!(state, AddingState::Idle);
                break;
            }
            Event::Accounts(_) | Event::Status(_) => {}
            other => panic!("expected the card's end, got {other:?}"),
        }
    }
    assert!(matches!(
        world.bench.next().await,
        Event::SignIn {
            state: crate::accounts::SignInState::Idle,
            ..
        }
    ));
    // It can be opened again.
    servers_card(&mut world, account).await;
    world.bench.stop().await;
}
