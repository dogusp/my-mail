//! The calendars and contacts beside an account's mail server, against a mail server and a calendar server on this computer.

use std::collections::HashMap;
use std::time::Duration;

use my_mail_auth::{AccountSecret, CredentialStoreError};
use my_mail_dav::fake::{FakeDav, Fault, Manner};
use my_mail_dav::{Finder, Kind, Service};
use my_mail_discover::Provider;
use my_mail_model::{AccountId, DavOrigin, DavServer, DavServers};
use my_mail_store::StoreError;
use my_mail_sync::Connectivity;
use secrecy::ExposeSecret as _;

use super::adding::{FILE, HOST, World, servers, typed};
use super::changing::until;
use super::imap_server::{EVERYTHING, Fake};
use super::internet::{PASSWORD, Page, settings_file};
use super::support::{Call, Door, Op, PATIENCE, failed, unavailable};
use super::syncing;
use crate::accounts::manager::beside::is_the_mails;
use crate::accounts::tokens::Davs;
use crate::accounts::{
    AddingCommand, AddingState, Beside, BesideCommand, BesideKind, BesideProblem, BesideState,
    LocalProblem, ServerName,
};
use crate::calendar::clients::{CalendarsAt, NoCalendars};
use crate::contacts::clients::{ContactsAt, NoContacts};
use crate::mail::Mailbox;
use crate::{Command, Event};

const HERE: [u8; 4] = [127, 0, 0, 1];
const OWN: &str = "only for calendars";
use BesideKind::{Calendars, Contacts};

/// A calendar server beside the mail. `is_mails` puts it where the mail server is; otherwise only the domain's own web server
/// points to it.
async fn world(manner: Manner, is_mails: bool) -> (World, FakeDav) {
    world_that_waits(manner, is_mails, Duration::from_secs(3600)).await
}

/// Who doesn't answer is asked again after `first_pause`.
async fn world_that_waits(
    manner: Manner,
    is_mails: bool,
    first_pause: Duration,
) -> (World, FakeDav) {
    let mut world = World::with(|imap, _| imap.user = "ann@example.org").await;
    let file = String::from_utf8(settings_file(HOST, HOST)).unwrap();
    let file = file.replace("%EMAILLOCALPART%", "%EMAILADDRESS%");
    world.internet.page(FILE, Page::File(file.into_bytes()));
    let fake = FakeDav::start(manner).await;
    fake.set_password(PASSWORD);
    if is_mails {
        fake.host("mail.example.net", HERE);
    }
    world.dav = Some(Davs {
        finder: Finder::for_tests(fake.network()).await.unwrap(),
        network: Some(fake.network()),
        first_pause,
    });
    world.restart().await;
    (world, fake)
}

async fn add(world: &mut World) -> AccountId {
    world.start("ann@example.org");
    loop {
        match world.state().await {
            AddingState::Password(_) => break,
            AddingState::Looking { .. } => {}
            other => panic!("{other:?}"),
        }
    }
    world.type_password(PASSWORD);
    world.added().await.0.id
}

/// Added, with both as they are once nothing is on its way.
async fn added(manner: Manner, is_mails: bool) -> (World, FakeDav, AccountId, Beside) {
    let (mut world, fake) = world(manner, is_mails).await;
    let account = add(&mut world).await;
    let beside = settled(&mut world).await;
    assert_eq!(beside.account, account);
    (world, fake, account, beside)
}

async fn settled(world: &mut World) -> Beside {
    let is_busy =
        |state: &BesideState| matches!(state, BesideState::Looking | BesideState::Checking { .. });
    loop {
        let beside = world.bench.beside().await;
        if !is_busy(&beside.calendars) && !is_busy(&beside.contacts) {
            return beside;
        }
    }
}

fn press(world: &World, command: BesideCommand) {
    world.bench.send(Command::Beside(command));
}

fn enter(
    account: AccountId,
    kind: BesideKind,
    address: &str,
    password: Option<&str>,
) -> BesideCommand {
    BesideCommand::Enter {
        account,
        kind,
        address: address.to_owned(),
        user: String::new(),
        password: password.map(typed),
    }
}

fn sign_in(account: AccountId, kind: BesideKind, password: &str) -> BesideCommand {
    sign_in_at(server("mail.", "example.net"), account, kind, password)
}

fn sign_in_at(
    server: ServerName,
    account: AccountId,
    kind: BesideKind,
    password: &str,
) -> BesideCommand {
    BesideCommand::SignIn {
        account,
        kind,
        server,
        user: String::new(),
        password: typed(password),
    }
}

fn server(before: &str, domain: &str) -> ServerName {
    ServerName {
        before: before.to_owned(),
        domain: domain.to_owned(),
    }
}

/// With the password of the mail.
fn there(before: &str, domain: &str) -> BesideState {
    BesideState::There {
        server: server(before, domain),
        own_password: false,
    }
}

/// With one of its own.
fn there_with_its_own(before: &str, domain: &str) -> BesideState {
    BesideState::There {
        server: server(before, domain),
        own_password: true,
    }
}

async fn stored(world: &World, account: AccountId) -> DavServers {
    world
        .bench
        .records
        .store
        .dav_servers(account)
        .await
        .unwrap()
}

/// The password that is kept for a server.
async fn password(world: &World, account: AccountId, server: &DavServer) -> Option<String> {
    let servers = world.bench.records.store.mail_servers(account).await;
    let identity = servers.unwrap().unwrap().mailbox().into();
    let secret = world.bench.vault.secret(&identity)?;
    Some(secret.for_dav(server)?.expose_secret().to_owned())
}

/// How many requests carried a password.
fn signed_in(fake: &FakeDav) -> usize {
    let requests = fake.requests();
    let with = requests
        .iter()
        .filter(|one| one.header("authorization").is_some());
    with.count()
}

#[tokio::test]
async fn both_at_the_mail_server_come_by_themselves() {
    let (world, fake, account, beside) = added(Manner::default(), true).await;
    assert_eq!(beside.calendars, there("mail.", "example.net"));
    assert_eq!(beside.contacts, there("mail.", "example.net"));
    let servers = stored(&world, account).await;
    for server in [servers.calendars.unwrap(), servers.contacts.unwrap()] {
        assert_eq!(server.address(), "https://mail.example.net/dav/");
        assert_eq!(server.origin(), DavOrigin::MailServer);
        assert_eq!(server.login(), "ann@example.org");
        // The domain named the mail server, and that is no more trusted here.
        assert!(server.only_public());
        let kept = password(&world, account, &server).await;
        assert_eq!(kept.as_deref(), Some(PASSWORD));
    }
    let can = world
        .bench
        .records
        .store
        .capabilities(account)
        .await
        .unwrap();
    assert!(can.calendar && can.contacts);
    assert!(signed_in(&fake) > 0);
}

#[tokio::test]
async fn a_server_somebody_named_gets_nothing_before_the_yes() {
    let (mut world, fake, account, beside) = added(Manner::default(), false).await;
    let asked = BesideState::Confirm {
        server: server("", "example.org"),
        is_elsewhere: false,
    };
    assert_eq!(beside.calendars, asked);
    assert_eq!(beside.contacts, asked);
    assert_eq!(signed_in(&fake), 0);
    assert_eq!(stored(&world, account).await, DavServers::default());

    // A yes to another server than the one that is asked about: nothing goes out, and the question stays.
    for shown in [
        server("", "example.net"),
        server("dav.", "example.org"),
        server("", ""),
    ] {
        press(
            &world,
            BesideCommand::Use {
                account,
                kind: Calendars,
                server: shown,
            },
        );
        assert_eq!(settled(&mut world).await.calendars, asked);
        assert_eq!(signed_in(&fake), 0);
    }

    press(
        &world,
        BesideCommand::Use {
            account,
            kind: Calendars,
            server: server("", "example.org"),
        },
    );
    let beside = settled(&mut world).await;
    assert_eq!(beside.calendars, there("", "example.org"));
    assert_eq!(beside.contacts, asked, "a yes is for one of them");
    let servers = stored(&world, account).await;
    let calendars = servers.calendars.unwrap();
    assert_eq!(calendars.origin(), DavOrigin::Website);
    assert!(calendars.only_public());
    assert_eq!(servers.contacts, None);

    // No: nothing is asked of it any more.
    let before = fake.requests().len();
    press(
        &world,
        BesideCommand::Leave {
            account,
            kind: Contacts,
        },
    );
    assert_eq!(settled(&mut world).await.contacts, BesideState::Declined);
    press(
        &world,
        BesideCommand::Use {
            account,
            kind: Contacts,
            server: server("", "example.org"),
        },
    );
    assert_eq!(settled(&mut world).await.contacts, BesideState::Declined);
    assert_eq!(fake.requests().len(), before);

    // It is kept, and looking again leaves it: only the user's own server ends it.
    world.restart().await;
    press(&world, BesideCommand::Look { account });
    assert_eq!(settled(&mut world).await.contacts, BesideState::Declined);
}

#[tokio::test]
async fn without_any_the_account_is_as_it_was() {
    let (mut world, fake) = world(Manner::default(), false).await;
    fake.fail("PROPFIND", "", Fault::status(404), usize::MAX);
    let account = add(&mut world).await;
    let beside = settled(&mut world).await;
    assert_eq!(beside.calendars, BesideState::Nothing);
    assert_eq!(beside.contacts, BesideState::Nothing);
    let can = world
        .bench
        .records
        .store
        .capabilities(account)
        .await
        .unwrap();
    assert!(!can.calendar && !can.contacts);
    // Looking once more finds what has come since.
    fake.recover();
    press(&world, BesideCommand::Look { account });
    let beside = settled(&mut world).await;
    assert!(matches!(beside.calendars, BesideState::Confirm { .. }));
    assert!(matches!(beside.contacts, BesideState::Confirm { .. }));
}

#[tokio::test]
async fn a_refused_mail_password_is_shown_once_and_one_of_its_own_is_for_both() {
    let (mut world, fake) = world(Manner::default(), true).await;
    fake.set_password(OWN);
    let account = add(&mut world).await;
    let beside = settled(&mut world).await;
    let asked = BesideState::NeedsPassword {
        server: server("mail.", "example.net"),
        user: "ann@example.org".to_owned(),
        refused_own: false,
    };
    assert_eq!(beside.calendars, asked);
    assert_eq!(beside.contacts, asked);
    assert_eq!(signed_in(&fake), 1, "servers close an account after a few");
    assert_eq!(stored(&world, account).await, DavServers::default());

    // A password that was typed for another server is not shown to this one.
    let other = server("dav.", "example.net");
    press(&world, sign_in_at(other, account, Calendars, OWN));
    assert_eq!(settled(&mut world).await.calendars, asked);
    assert_eq!(signed_in(&fake), 1);

    press(&world, sign_in(account, Calendars, "wrong"));
    let refused = BesideState::NeedsPassword {
        server: server("mail.", "example.net"),
        user: "ann@example.org".to_owned(),
        refused_own: true,
    };
    assert_eq!(settled(&mut world).await.calendars, refused);
    // It is still known when the card comes again later.
    press(&world, BesideCommand::Show { account });
    let beside = settled(&mut world).await;
    assert_eq!((beside.calendars, &beside.contacts), (refused, &asked));
    press(&world, sign_in(account, Calendars, OWN));
    let mut beside = settled(&mut world).await;
    while beside.contacts == asked {
        beside = settled(&mut world).await;
    }
    assert_eq!(beside.calendars, there_with_its_own("mail.", "example.net"));
    assert_eq!(beside.contacts, there_with_its_own("mail.", "example.net"));
    let servers = stored(&world, account).await;
    let calendars = servers.calendars.unwrap();
    assert_eq!(
        password(&world, account, &calendars).await.as_deref(),
        Some(OWN)
    );
    let mail = world.bench.records.store.mail_servers(account).await;
    let mail = mail.unwrap().unwrap();
    let kept = world.bench.vault.secret(&mail.mailbox().into()).unwrap();
    let mails = kept.for_incoming(mail.incoming()).unwrap();
    assert_eq!(mails.expose_secret(), PASSWORD, "the mail keeps its own");

    // With none left at the server, its password goes too.
    for kind in [Calendars, Contacts] {
        press(&world, BesideCommand::Leave { account, kind });
        settled(&mut world).await;
        let left = stored(&world, account).await;
        assert_eq!(left.calendars, None);
        let kept = password(&world, account, &calendars).await;
        assert_eq!(kept.is_some(), kind == Calendars, "{kind:?}");
    }
    let can = world
        .bench
        .records
        .store
        .capabilities(account)
        .await
        .unwrap();
    assert!(!can.calendar && !can.contacts);
}

#[tokio::test]
async fn a_typed_server_may_be_anywhere_and_have_its_own_password() {
    let (mut world, fake, account, _) = added(Manner::default(), false).await;
    fake.set_password(OWN);
    for (address, problem) in [
        ("http://dav.example.org", BesideProblem::NoEncryption),
        ("ftp://dav.example.org", BesideProblem::BadAddress),
        ("", BesideProblem::BadAddress),
    ] {
        press(&world, enter(account, Calendars, address, Some(OWN)));
        let state = settled(&mut world).await.calendars;
        assert_eq!(state, BesideState::Failed(problem), "{address}");
    }
    press(
        &world,
        enter(account, Calendars, "dav.example.org", Some(OWN)),
    );
    let state = settled(&mut world).await.calendars;
    assert_eq!(state, there_with_its_own("dav.", "example.org"));
    let calendars = stored(&world, account).await.calendars.unwrap();
    assert_eq!(calendars.origin(), DavOrigin::Typed);
    assert!(!calendars.only_public());
    assert_eq!(
        password(&world, account, &calendars).await.as_deref(),
        Some(OWN)
    );

    // Another one in its place; the password of the first is nobody's any more.
    press(&world, enter(account, Calendars, "example.net", Some(OWN)));
    fake.host("example.net", HERE);
    let mut state = settled(&mut world).await.calendars;
    if matches!(state, BesideState::Failed(_)) {
        press(
            &world,
            BesideCommand::TryAgain {
                account,
                kind: Calendars,
            },
        );
        state = settled(&mut world).await.calendars;
    }
    assert_eq!(state, there_with_its_own("", "example.net"));
    assert_eq!(password(&world, account, &calendars).await, None);
}

#[tokio::test]
async fn a_further_server_gets_the_password_only_when_allowed() {
    let manner = Manner {
        home_host: Some("p1.example.net".to_owned()),
        ..Manner::default()
    };
    let (mut world, fake) = world(manner, true).await;
    fake.host("p1.example.net", HERE);
    let account = add(&mut world).await;
    let beside = settled(&mut world).await;
    let asked = BesideState::OtherServer {
        server: server("p1.", "example.net"),
        port: 443,
    };
    assert_eq!(beside.calendars, asked);
    let hosts = |fake: &FakeDav| {
        let requests = fake.requests();
        requests.iter().any(|one| one.host.starts_with("p1."))
    };
    assert!(!hosts(&fake));
    // A yes to another name or port is none.
    for (name, port) in [("p2.", 443), ("p1.", 8443)] {
        press(
            &world,
            BesideCommand::Allow {
                account,
                kind: Calendars,
                server: server(name, "example.net"),
                port,
            },
        );
        assert_eq!(settled(&mut world).await.calendars, asked);
        assert!(!hosts(&fake));
    }
    // A password is no answer to this question.
    press(&world, sign_in(account, Calendars, PASSWORD));
    assert_eq!(settled(&mut world).await.calendars, asked);
    press(
        &world,
        BesideCommand::Allow {
            account,
            kind: Calendars,
            server: server("p1.", "example.net"),
            port: 443,
        },
    );
    assert_eq!(
        settled(&mut world).await.calendars,
        there("mail.", "example.net")
    );
    assert!(hosts(&fake));
    let calendars = stored(&world, account).await.calendars.unwrap();
    assert_eq!(calendars.others().len(), 1);
    assert_eq!(calendars.others()[0].0, "p1.example.net");
}

#[tokio::test]
async fn what_is_kept_is_known_after_a_restart_and_can_get_a_new_password() {
    let (mut world, fake, account, _) = added(Manner::default(), true).await;
    world.restart().await;
    fake.clear_requests();
    press(&world, BesideCommand::Show { account });
    let beside = world.bench.beside().await;
    assert_eq!(beside.calendars, there("mail.", "example.net"));
    assert_eq!(beside.contacts, there("mail.", "example.net"));
    press(&world, BesideCommand::Look { account });
    world.bench.beside().await;
    assert_eq!(fake.requests().len(), 0, "nothing is missing");
    fake.set_password(OWN);
    press(&world, sign_in(account, Contacts, OWN));
    let own = there_with_its_own("mail.", "example.net");
    assert_eq!(settled(&mut world).await.contacts, own);
    // Which of the two passwords it is, is known without the keyring.
    world.restart().await;
    press(&world, BesideCommand::Show { account });
    assert_eq!(world.bench.beside().await.contacts, own);
    let contacts = stored(&world, account).await.contacts.unwrap();
    assert_eq!(
        password(&world, account, &contacts).await.as_deref(),
        Some(OWN)
    );
}

/// "dav.example.net didn't answer. my-mail tries again by itself."
#[tokio::test]
async fn a_server_that_doesnt_answer_is_asked_again_without_the_user() {
    let unanswered = BesideState::Failed(BesideProblem::Offline);
    for waits in [true, false] {
        let first_pause = if waits {
            Duration::from_millis(50)
        } else {
            Duration::from_secs(3600)
        };
        let (mut world, fake) = world_that_waits(Manner::default(), false, first_pause).await;
        let account = add(&mut world).await;
        settled(&mut world).await;
        // No computer has this name yet.
        press(&world, enter(account, Calendars, "example.net", None));
        let beside = settled(&mut world).await;
        assert_eq!(beside.calendars, unanswered);
        assert_eq!(beside.calendars_at, Some(server("", "example.net")));
        fake.host("example.net", HERE);
        if !waits {
            // The network is back.
            world.bench.network.send_replace(Connectivity::Online);
        }
        loop {
            match settled(&mut world).await.calendars {
                BesideState::There { .. } => break,
                state => assert_eq!(state, unanswered),
            }
        }
        assert!(stored(&world, account).await.calendars.is_some());
    }
}

#[tokio::test]
async fn what_fails_here_is_said_and_tried_again() {
    let (mut world, fake, account, _) = added(Manner::default(), false).await;
    let vault = world.bench.vault.clone();
    let again = BesideCommand::TryAgain {
        account,
        kind: Calendars,
    };
    // The secret could not be saved: the account has no calendars.
    vault.fail(Op::Save, failed());
    press(
        &world,
        BesideCommand::Use {
            account,
            kind: Calendars,
            server: server("", "example.org"),
        },
    );
    let state = settled(&mut world).await.calendars;
    let is_local = |state: &BesideState, part| matches!(state, BesideState::Failed(BesideProblem::Local { problem, .. }) if *problem == part);
    assert!(is_local(&state, LocalProblem::Keyring), "{state:?}");
    assert_eq!(stored(&world, account).await, DavServers::default());

    world
        .bench
        .records
        .fail(Call::SetDavServers, StoreError::Closed);
    press(&world, again.clone());
    let state = settled(&mut world).await.calendars;
    assert!(is_local(&state, LocalProblem::Storage), "{state:?}");

    // Nobody signed in yet when the mail's password can't be read.
    let before = signed_in(&fake);
    vault.fail(Op::Load, failed());
    press(&world, again.clone());
    let state = settled(&mut world).await.calendars;
    assert!(is_local(&state, LocalProblem::KeyringUnread), "{state:?}");
    assert_eq!(signed_in(&fake), before);

    vault.fail(Op::Load, unavailable());
    press(&world, again.clone());
    let state = settled(&mut world).await.calendars;
    assert_eq!(state, BesideState::Failed(BesideProblem::NoKeyring));

    // The user is asked to open it, once for each press.
    vault.set_door(Door::Locked);
    press(&world, again.clone());
    let state = settled(&mut world).await.calendars;
    assert_eq!(state, BesideState::Failed(BesideProblem::KeyringLocked));
    assert_eq!(vault.windows(), 1);
    vault.will_answer(true);
    fake.fail("PROPFIND", "/dav/", Fault::status(500), usize::MAX);
    press(&world, again.clone());
    let state = settled(&mut world).await.calendars;
    assert!(
        matches!(state, BesideState::Failed(BesideProblem::Other { .. })),
        "{state:?}"
    );
    fake.recover();
    press(&world, again);
    let state = settled(&mut world).await.calendars;
    assert_eq!(state, there("", "example.org"));
}

#[tokio::test]
async fn an_account_that_is_removed_meanwhile_gets_nothing() {
    let (mut world, _fake, account, _) = added(Manner::default(), false).await;
    let gate = world.bench.vault.hold(Op::Save);
    press(
        &world,
        BesideCommand::Use {
            account,
            kind: Calendars,
            server: server("", "example.org"),
        },
    );
    // Its secret is being saved while the account is removed for good.
    tokio::time::timeout(PATIENCE, async {
        while world.bench.vault.calls().last() != Some(&Op::Save) {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    world.bench.send(Command::RemoveAccount { account });
    assert_eq!(world.bench.list().await.len(), 0);
    world.bench.count(0).await;
    assert!(matches!(world.bench.next().await, Event::AccountRemoved(_)));
    world.bench.send(Command::FinishRemovingAccount { account });
    drop(gate);
    tokio::time::timeout(PATIENCE, async {
        while world.bench.vault.secrets() > 0 || !world.bench.rows().await.is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    world.bench.quiet().await;
    press(&world, BesideCommand::Show { account });
    world.bench.quiet().await;
    assert_eq!(world.bench.vault.secrets(), 0);
}

/// Presses "Use" for the calendars and waits until the server has let the mail's password in, while nothing can be written.
async fn uses_the_mails_password(world: &World, fake: &FakeDav, account: AccountId) {
    press(
        world,
        BesideCommand::Use {
            account,
            kind: Calendars,
            server: server("", "example.org"),
        },
    );
    until("the server is asked", async || signed_in(fake) > 0).await;
}

#[tokio::test]
async fn a_mail_password_that_changed_meanwhile_is_not_noted_for_the_calendars() {
    let (mut world, fake, account, _) = added(Manner::default(), false).await;
    let shared = world.bench.shared.clone();
    let writes = shared.writes.lock().await;
    uses_the_mails_password(&world, &fake, account).await;
    let servers = world.bench.records.store.mail_servers(account).await;
    let servers = servers.unwrap().unwrap();
    let new = AccountSecret::of_mail(&servers, "new at the provider".to_owned().into(), None);
    let everything = [(servers.mailbox().into(), new)];
    world.bench.vault.has_again(everything.into());
    drop(writes);
    let state = settled(&mut world).await.calendars;
    let BesideState::Failed(BesideProblem::Other { details }) = &state else {
        panic!("expected the reason, got {state:?}");
    };
    assert!(details.contains("changed meanwhile"), "{details}");
    assert_eq!(stored(&world, account).await, DavServers::default());
    // Asked once more, the new one is tried, and it is refused there.
    press(
        &world,
        BesideCommand::TryAgain {
            account,
            kind: Calendars,
        },
    );
    let state = settled(&mut world).await.calendars;
    assert!(matches!(state, BesideState::NeedsPassword { .. }));
}

#[tokio::test]
async fn an_account_that_waits_for_its_removal_gets_no_calendars() {
    let (mut world, fake, account, _) = added(Manner::default(), false).await;
    let shared = world.bench.shared.clone();
    let vault = world.bench.vault.clone();
    let count = |op: Op| vault.calls().iter().filter(|one| **one == op).count();
    let writes = shared.writes.lock().await;
    uses_the_mails_password(&world, &fake, account).await;
    // The write begins and reads the keyring first; the account is removed then, which can still be undone.
    let (loads, saves) = (count(Op::Load), count(Op::Save));
    let gate = vault.hold(Op::Load);
    drop(writes);
    until("the write begins", async || count(Op::Load) > loads).await;
    world.bench.send(Command::RemoveAccount { account });
    assert_eq!(world.bench.list().await.len(), 0);
    world.bench.count(0).await;
    assert!(matches!(world.bench.next().await, Event::AccountRemoved(_)));
    drop(gate);
    // Whoever is waited for at the end has written by then.
    drop(shared);
    world.restart().await;
    assert_eq!(count(Op::Save), saves);
}

/// The address is of a provider my-mail knows, but the mail is read elsewhere: that password is not the provider's.
#[tokio::test]
async fn a_password_for_ones_own_server_does_not_go_to_the_provider_of_the_address() {
    for host in ["localhost", HOST] {
        let (mut world, fake) = world(Manner::default(), false).await;
        let mut servers = servers(host);
        servers.incoming.user = "ann@example.org".to_owned();
        world.start("ann@fastmail.com");
        world.press(AddingCommand::EnterServers);
        while !matches!(world.state().await, AddingState::ByHand { .. }) {}
        world.press(AddingCommand::UseServers(Box::new(servers)));
        let (account, _) = world.added().await;
        let beside = settled(&mut world).await;
        assert_eq!(beside.calendars, BesideState::Nothing, "{host}");
        assert_eq!(beside.contacts, BesideState::Nothing, "{host}");
        assert!(fake.requests().is_empty(), "{host}");
        // The user can still say where they are.
        press(
            &world,
            enter(account.id, Calendars, "dav.example.org", None),
        );
        assert_eq!(
            settled(&mut world).await.calendars,
            there("dav.", "example.org"),
            "{host}"
        );
    }
}

#[test]
fn whose_a_mail_server_is() {
    let service =
        |base: &str| Service::of_account(Kind::Contacts, base, false, Vec::new()).unwrap();
    for (base, mail, provider, is_same) in [
        (
            "https://carddav.fastmail.com/",
            "imap.fastmail.com",
            None,
            true,
        ),
        (
            "https://carddav.fastmail.com/",
            "mail.example.net",
            None,
            false,
        ),
        ("https://carddav.fastmail.com/", "192.0.2.1", None, false),
        (
            "https://contacts.icloud.com/",
            "imap.mail.me.com",
            Some(Provider::ICloud),
            true,
        ),
        (
            "https://contacts.icloud.com/",
            "imap.fastmail.com",
            Some(Provider::Fastmail),
            false,
        ),
        (
            "https://carddav.gmx.de/",
            "imap.gmx.net",
            Some(Provider::Gmx),
            true,
        ),
        (
            "https://carddav.gmx.com/",
            "imap.gmx.net",
            Some(Provider::Gmx),
            false,
        ),
    ] {
        let service = service(base);
        assert_eq!(
            is_the_mails(&service, mail, provider),
            is_same,
            "{base} {mail}"
        );
    }
}

#[tokio::test]
async fn a_password_for_one_server_is_not_tried_at_another() {
    let (mut world, fake) = world(Manner::default(), true).await;
    fake.set_password(OWN);
    let account = add(&mut world).await;
    settled(&mut world).await;
    press(
        &world,
        enter(account, Contacts, "dav.example.org", Some("wrong")),
    );
    let asked = BesideState::NeedsPassword {
        server: server("dav.", "example.org"),
        user: "ann@example.org".to_owned(),
        refused_own: true,
    };
    assert_eq!(settled(&mut world).await.contacts, asked);
    let there_so_far = |fake: &FakeDav| {
        let requests = fake.requests();
        let there = requests.iter().filter(|one| one.host.starts_with("dav."));
        there.count()
    };
    let before = there_so_far(&fake);
    press(&world, sign_in(account, Calendars, OWN));
    let beside = settled(&mut world).await;
    assert_eq!(beside.calendars, there_with_its_own("mail.", "example.net"));
    assert_eq!(beside.contacts, asked);
    assert_eq!(there_so_far(&fake), before);
}

#[test]
fn nothing_private_is_shown_for_logs() {
    let account = AccountId::from_hyphenated("0190a000-0000-7000-8000-000000000001").unwrap();
    let shown = format!(
        "{:?} {:?} {:?}",
        enter(account, Calendars, "dav.example.org", Some(OWN)),
        there("dav.", "example.org"),
        BesideState::Failed(BesideProblem::Other {
            details: "dav.example.org".to_owned()
        })
    );
    assert_eq!(shown, "Enter(Calendars) There Failed(Other)");
}

/// What the account's own page shows: the calendars that were found with it, and its servers.
#[tokio::test]
async fn the_accounts_page_says_what_works_and_where_it_is() {
    let (mut world, _fake, account, _) = added(Manner::default(), true).await;
    world.bench.send(Command::ShowAccount { account });
    let Event::AccountPage {
        account: of,
        page: Ok(page),
    } = world.bench.next().await
    else {
        panic!("expected the page");
    };
    assert_eq!(of, account);
    assert!(page.can.calendar && page.can.contacts);
    assert!(!page.can.automatic_replies && !page.can.focused);
    let servers = page.servers.unwrap();
    assert_eq!(servers.incoming, HOST);
    assert_eq!(servers.outgoing, HOST);

    // A database that fails is said; an account that is gone has no page.
    world
        .bench
        .records
        .fail(Call::MailServers, StoreError::OrderMismatch);
    world.bench.send(Command::ShowAccount { account });
    let Event::AccountPage {
        page: Err(details), ..
    } = world.bench.next().await
    else {
        panic!("expected a failure");
    };
    assert_ne!(details, "");
    world.bench.send(Command::RemoveAccount { account });
    assert_eq!(world.bench.list().await.len(), 0);
    world.bench.count(0).await;
    assert!(matches!(world.bench.next().await, Event::AccountRemoved(_)));
    world.bench.send(Command::ShowAccount { account });
    world.bench.quiet().await;
}

/// What works with an account's calendars, as the calendar's hub gets it.
fn calendars_of(world: &World, account: AccountId) -> impl Mailbox + use<> {
    let mailboxes = world.bench.shared.mailboxes();
    let mailboxes = mailboxes.borrow();
    let mut all = mailboxes.iter();
    let (_, found) = all.find(|(id, _)| *id == account).unwrap();
    found.clone()
}

#[tokio::test]
async fn the_calendars_are_reached_with_the_password_kept_for_them() {
    let (mut world, fake, account, _) = added(Manner::default(), true).await;
    let server = stored(&world, account).await.calendars.unwrap();
    for is_restarted in [false, true] {
        if is_restarted {
            world.restart().await;
        }
        let mailbox = calendars_of(&world, account);
        let none = mailbox.calendars_at(None).await;
        assert!(matches!(none, Err(NoCalendars::Nowhere)));
        let Ok(CalendarsAt::Server(client)) = mailbox.calendars_at(Some(&server)).await else {
            panic!("the server is known: {is_restarted}")
        };
        let before = signed_in(&fake);
        client.homes().await.unwrap();
        assert!(signed_in(&fake) > before, "{is_restarted}");
    }
    let mailbox = calendars_of(&world, account);
    let vault = world.bench.vault.clone();
    vault.fail(Op::Load, CredentialStoreError::Locked);
    let locked = mailbox.calendars_at(Some(&server)).await;
    assert!(matches!(locked, Err(NoCalendars::KeyringLocked)));
    vault.fail(Op::Load, failed());
    let broken = mailbox.calendars_at(Some(&server)).await;
    assert!(matches!(broken, Err(NoCalendars::Other(_))));
    // Nothing is kept for it, or nothing that can be read: the user signs in again.
    vault.fail(Op::Load, CredentialStoreError::Corrupt);
    let corrupt = mailbox.calendars_at(Some(&server)).await;
    assert!(matches!(corrupt, Err(NoCalendars::SignInAgain)));
    let kept = vault.everything();
    vault.has_again(HashMap::new());
    let gone = mailbox.calendars_at(Some(&server)).await;
    assert!(matches!(gone, Err(NoCalendars::SignInAgain)));
    vault.has_again(kept);
    assert!(mailbox.calendars_at(Some(&server)).await.is_ok());
    // One that is no more works with nothing.
    world.restart().await;
    let old = mailbox.calendars_at(Some(&server)).await;
    assert!(matches!(old, Err(NoCalendars::Changing)));
}

/// What was read at one server is never written among the calendars of another: whoever works there is asked to end, and the
/// change waits for it.
#[tokio::test]
async fn the_server_is_changed_when_nobody_works_with_the_old_one() {
    let (mut world, fake, account, _) = added(Manner::default(), true).await;
    let old = stored(&world, account).await.calendars.unwrap();
    fake.set_password(OWN);
    let places = world.bench.shared.places.clone();
    let mut working = places.work(account).await;
    let other = enter(account, Calendars, "dav.example.org", Some(OWN));
    press(&world, other);
    tokio::time::timeout(PATIENCE, working.is_unwanted())
        .await
        .unwrap();
    assert_eq!(stored(&world, account).await.calendars, Some(old.clone()));
    drop(working);
    assert_eq!(
        settled(&mut world).await.calendars,
        there_with_its_own("dav.", "example.org")
    );
    let new = stored(&world, account).await.calendars.unwrap();
    assert_ne!(new, old);
    assert_eq!(password(&world, account, &new).await.as_deref(), Some(OWN));
    // Nobody is kept out afterwards, and contacts ask nobody to end.
    let mut working = tokio::time::timeout(PATIENCE, places.work(account))
        .await
        .unwrap();
    let other = enter(account, Contacts, "dav.example.org", Some(OWN));
    press(&world, other);
    assert_eq!(
        settled(&mut world).await.contacts,
        there_with_its_own("dav.", "example.org")
    );
    let soon = Duration::from_millis(50);
    let unwanted = tokio::time::timeout(soon, working.is_unwanted()).await;
    assert!(unwanted.is_err());
}

/// The same for the contacts, which are another place: the calendars stay where they are, and whoever works there goes on.
#[tokio::test]
async fn the_contacts_are_reached_and_change_places_by_themselves() {
    let (mut world, fake, account, _) = added(Manner::default(), true).await;
    let server = stored(&world, account).await.contacts.unwrap();
    let mailbox = calendars_of(&world, account);
    let none = mailbox.contacts_at(None).await;
    assert!(matches!(none, Err(NoContacts::Nowhere)));
    let Ok(ContactsAt::Server(client)) = mailbox.contacts_at(Some(&server)).await else {
        panic!("the server is known")
    };
    let before = signed_in(&fake);
    client.homes().await.unwrap();
    assert!(signed_in(&fake) > before);
    let vault = world.bench.vault.clone();
    vault.fail(Op::Load, CredentialStoreError::Locked);
    let locked = mailbox.contacts_at(Some(&server)).await;
    assert!(matches!(locked, Err(NoContacts::KeyringLocked)));
    vault.fail(Op::Load, failed());
    let broken = mailbox.contacts_at(Some(&server)).await;
    assert!(matches!(broken, Err(NoContacts::Other(_))));
    vault.fail(Op::Load, CredentialStoreError::Corrupt);
    let corrupt = mailbox.contacts_at(Some(&server)).await;
    assert!(matches!(corrupt, Err(NoContacts::SignInAgain)));

    fake.set_password(OWN);
    let shared = world.bench.shared.clone();
    let mut calendars = shared.places.work(account).await;
    let mut contacts = shared.address_books.work(account).await;
    let other = enter(account, Contacts, "dav.example.org", Some(OWN));
    press(&world, other);
    tokio::time::timeout(PATIENCE, contacts.is_unwanted())
        .await
        .unwrap();
    assert_eq!(stored(&world, account).await.contacts, Some(server));
    drop(contacts);
    assert_eq!(
        settled(&mut world).await.contacts,
        there_with_its_own("dav.", "example.org")
    );
    let soon = Duration::from_millis(50);
    let unwanted = tokio::time::timeout(soon, calendars.is_unwanted()).await;
    assert!(unwanted.is_err());

    world.restart().await;
    let old = mailbox.contacts_at(None).await;
    assert!(matches!(old, Err(NoContacts::Changing)));
}

#[tokio::test]
async fn work_that_does_not_end_leaves_the_server_as_it_was() {
    let (mut world, fake, account, _) = added(Manner::default(), true).await;
    let limit = Duration::from_millis(50);
    world.bench.shared.work_ends_within.set(limit).unwrap();
    let old = stored(&world, account).await.calendars;
    fake.set_password(OWN);
    let working = world.bench.shared.places.work(account).await;
    let other = enter(account, Calendars, "dav.example.org", Some(OWN));
    press(&world, other);
    let state = settled(&mut world).await.calendars;
    let is_told = matches!(
        &state,
        BesideState::Failed(BesideProblem::Other { details }) if details.contains("still being read")
    );
    assert!(is_told, "{state:?}");
    assert_eq!(stored(&world, account).await.calendars, old);
    let kept = password(&world, account, old.as_ref().unwrap()).await;
    assert_eq!(kept.as_deref(), Some(PASSWORD));
    drop(working);
    let kind = Calendars;
    press(&world, BesideCommand::TryAgain { account, kind });
    assert_eq!(
        settled(&mut world).await.calendars,
        there_with_its_own("dav.", "example.org")
    );
}

/// Everything the calendar server was shown to let somebody in.
fn shown_to(fake: &FakeDav) -> Vec<String> {
    let requests = fake.requests();
    let shown = requests
        .iter()
        .filter_map(|one| one.header("authorization"));
    shown.map(str::to_owned).collect()
}

/// The mail's password was typed for the old mail server and agreed to go to the calendar server; the one of the new mail server was not.
#[tokio::test]
async fn the_password_of_another_mail_server_never_goes_to_the_old_calendars() {
    const NEW: &str = "secret of the new server";
    // The answer the old server gave, and what the user presses once the mail is somewhere else.
    for (fails, asks) in [(Some(500), "again"), (None, "allow"), (None, "sign in")] {
        let manner = Manner {
            home_host: (asks == "allow").then(|| "p1.example.net".to_owned()),
            ..Manner::default()
        };
        let (mut world, dav) = world(manner, false).await;
        dav.host("p1.example.net", HERE);
        let (old, new) = (
            Fake::with_mails(EVERYTHING, 1),
            Fake::with_mails(EVERYTHING, 2),
        );
        NEW.clone_into(&mut new.state().password);
        let old_port = syncing::put_up(&world, &old).await;
        let new_port = syncing::put_up(&world, &new).await;
        let account = syncing::add(&mut world, old_port).await.id;
        settled(&mut world).await;
        if let Some(status) = fails {
            dav.fail("PROPFIND", "/dav/", Fault::status(status), usize::MAX);
        } else if asks == "sign in" {
            dav.set_password(OWN);
        }
        press(&world, enter(account, Calendars, "dav.example.org", None));
        settled(&mut world).await;
        assert!(!shown_to(&dav).is_empty(), "the old one was agreed to");

        syncing::servers_card(&mut world, account).await;
        let mut to = syncing::other(new_port);
        to.password = typed(NEW);
        world.press(AddingCommand::UseServers(Box::new(to)));
        until("the servers changed", async || {
            syncing::port_of(&world, account).await == new_port
        })
        .await;
        let changed = syncing::end(&mut world).await;
        assert!(
            matches!(changed, AddingState::ServersChanged { .. }),
            "{changed:?}"
        );
        let beside = settled(&mut world).await;
        assert_eq!(
            beside.calendars,
            BesideState::Unknown,
            "what was asked is over"
        );

        dav.recover();
        dav.set_password(NEW);
        dav.clear_requests();
        let kind = Calendars;
        press(
            &world,
            match asks {
                "again" => BesideCommand::TryAgain { account, kind },
                "allow" => BesideCommand::Allow {
                    account,
                    kind,
                    server: server("p1.", "example.net"),
                    port: 443,
                },
                _ => sign_in(account, kind, OWN),
            },
        );
        press(&world, BesideCommand::Show { account });
        settled(&mut world).await;
        assert_eq!(shown_to(&dav), [] as [String; 0], "{asks}");
        assert_eq!(stored(&world, account).await.calendars, None);
    }
}

/// "Try again" is never a button that does nothing, also where nothing was asked of a server yet.
#[tokio::test]
async fn trying_again_begins_again_where_the_mails_servers_could_not_be_read() {
    let (mut world, _fake, account, _) = added(Manner::default(), true).await;
    let kind = Calendars;
    for begin in [
        enter(account, kind, "mail.example.net", None),
        BesideCommand::Look { account },
    ] {
        if matches!(begin, BesideCommand::Look { .. }) {
            // Nobody looked for them yet: what the user chose to have none of is not looked for.
            let mut kept = stored(&world, account).await;
            kept.calendars = None;
            let store = &world.bench.records.store;
            store.set_dav_servers(account, kept, false).await.unwrap();
            world.restart().await;
        } else {
            press(&world, BesideCommand::Leave { account, kind });
            settled(&mut world).await;
        }
        let failing = StoreError::Closed;
        world.bench.records.fail(Call::MailServers, failing);
        press(&world, begin.clone());
        let state = settled(&mut world).await.calendars;
        assert!(matches!(state, BesideState::Failed(_)), "{state:?}");
        press(&world, BesideCommand::TryAgain { account, kind });
        let state = settled(&mut world).await.calendars;
        assert!(
            matches!(state, BesideState::There { .. }),
            "{begin:?}: {state:?}"
        );
        assert!(stored(&world, account).await.calendars.is_some());
    }
}

#[tokio::test]
async fn trying_again_after_leaving_failed_leaves() {
    let (mut world, fake, account, _) = added(Manner::default(), true).await;
    let kind = Calendars;
    fake.clear_requests();
    let failing = StoreError::Closed;
    world.bench.records.fail(Call::SetDavServers, failing);
    press(&world, BesideCommand::Leave { account, kind });
    let state = settled(&mut world).await.calendars;
    assert!(matches!(state, BesideState::Failed(_)), "{state:?}");
    assert!(stored(&world, account).await.calendars.is_some());
    press(&world, BesideCommand::TryAgain { account, kind });
    assert_eq!(settled(&mut world).await.calendars, BesideState::Declined);
    assert_eq!(stored(&world, account).await.calendars, None);
    assert_eq!(fake.requests().len(), 0, "the server is not asked for it");
}

#[tokio::test]
async fn trying_again_reads_what_the_account_has_when_that_could_not_be_read() {
    let (mut world, _fake, account, _) = added(Manner::default(), true).await;
    let kind = Calendars;
    world.restart().await;
    let failing = StoreError::Closed;
    world.bench.records.fail(Call::DavServers, failing);
    press(&world, BesideCommand::Show { account });
    let state = settled(&mut world).await.calendars;
    assert!(matches!(state, BesideState::Failed(_)), "{state:?}");
    press(&world, BesideCommand::TryAgain { account, kind });
    let state = settled(&mut world).await.calendars;
    assert!(matches!(state, BesideState::There { .. }), "{state:?}");
}
