//! One account has one change at a time, and a password goes only to the server it was given for: when two changes meet, when
//! my-mail is stopped between the keyring and the database, and when the keyring is locked.

use std::time::{Duration, Instant};

use my_mail_auth::AccountSecret;
use my_mail_model::{AccountId, MailServers};
use my_mail_store::StoreError;
use my_mail_sync::Activity;
use secrecy::{ExposeSecret as _, SecretString};

use super::adding::{ANN, World, by_hand, typed};
use super::imap_server::{EVERYTHING, Fake, PASSWORD};
use super::support::{Call, Door, Op, PATIENCE, failed};
use super::syncing::{
    HERE, Hub, add, at, end, kept, other, port_of, put_up, servers_card, work_of,
};
use crate::accounts::ports::Records;
use crate::accounts::{AddingCommand, AddingState, LocalProblem, TypedServers};
use crate::{Command, Event};

const NEW: &str = "for the new server alone";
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

async fn until(what: &str, is_so: impl AsyncFn() -> bool) {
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
    world.press(AddingCommand::SignIn(typed(NEW)));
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
) -> std::collections::HashMap<my_mail_model::Identity, AccountSecret> {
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

/// Starts again with what the keyring held then, and waits until it is in order.
async fn starts_with(
    world: &mut World,
    account: AccountId,
    everything: std::collections::HashMap<my_mail_model::Identity, AccountSecret>,
) {
    world.bench.vault.has_again(everything);
    world.restart().await;
    let mut hub = Hub::over(world);
    hub.up_to_date(account).await;
    until("the change is settled", async || {
        world.bench.vault.secrets() == 1 && !secret_of(world, account).await.is_unsettled()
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
    world.bench.vault.has_again(everything);
    world.restart().await;
    world.bench.vault.fail(Op::Delete, failed());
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

/// The password for calendars of an account, which no card asks for.
fn put_calendar(world: &World, mut secret: AccountSecret, servers: &MailServers) {
    secret.dav_password = Some(SecretString::from("calendar"));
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
    let calendar = |secret: AccountSecret| secret.dav_password.unwrap().expose_secret().to_owned();
    vault.set_door(Door::Locked);
    world.press(AddingCommand::SignIn(typed(PASSWORD)));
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
    world.press(AddingCommand::SignIn(typed(PASSWORD)));
    assert!(matches!(end(&mut world).await, AddingState::Renewed { .. }));
    assert!(secret_of(&world, account).await.dav_password.is_some());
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
            problem: LocalProblem::Keyring,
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
    world.press(AddingCommand::SignIn(typed("new at the provider")));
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
    Records::change_servers(records, account, moved, false)
        .await
        .unwrap();
    world.press(AddingCommand::SignIn(typed(PASSWORD)));
    let state = end(&mut world).await;
    let AddingState::Local { details, .. } = &state else {
        panic!("expected the reason, got {state:?}");
    };
    assert!(details.contains("changed meanwhile"), "{details}");
    assert!(secret_of(&world, account).await.fits(&before));
}
