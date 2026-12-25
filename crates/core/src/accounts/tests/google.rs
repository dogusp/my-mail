//! Gmail, both ways: with an app password, and with the user's own client at Google, against a made-up Google on this
//! computer: the sign-in in the browser, the account, its mail, and everything that can go wrong (`docs/DESIGN.md` §3.33).

use std::path::PathBuf;
use std::time::Duration;

use my_mail_auth::AccountSecret;
use my_mail_gmail::fake::{FakeGmail, Fault};
use my_mail_gmail::sign_in::scope::{GMAIL, GMAIL_SETTINGS};
use my_mail_gmail::sign_in::{GoogleAuthenticator, SignInConfig};
use my_mail_gmail::{GmailConfig, RetryPolicy};
use my_mail_model::{
    AccountId, AppRegistration, Capabilities, ConfirmedFolders, DisplayName, Encryption, Identity,
    MailAccess, NewAccess, NewAccount, Permissions,
};
use my_mail_store::StoreError;
use my_mail_sync::{Activity, Connectivity};
use secrecy::ExposeSecret as _;
use url::Url;

use super::adding::{World, typed};
use super::changing::until;
use super::internet::{Mail, PASSWORD, Tls};
use super::support::{Call, Door, Op, Visit, failed};
use super::syncing::{Hub, until_inbox_has};
use crate::accounts::tokens::Google;
use crate::accounts::{
    AddingCommand, AddingState, ClientProblem, GoogleProblem, LeftOut, LocalProblem, ParentWindow,
    Permission, PermissionCommand, PermissionState, ServerFields, TypedServers,
};
use crate::{AccountSummary, Command, Event};

/// What is typed; the made-up Google signs in [`SIGNED_IN`].
pub(super) const TYPED: &str = "ada@gmail.com";
pub(super) const SIGNED_IN: &str = "ada@example.com";
pub(super) const SUBJECT: &str = "100000000000000000001";

pub(super) async fn with_google() -> (World, FakeGmail) {
    let gmail = FakeGmail::start().await;
    let retry = RetryPolicy::new(1, Duration::from_millis(1), Duration::from_millis(5));
    let accounts = SignInConfig::default().with_accounts(gmail.accounts());
    let google = Google {
        authenticator: GoogleAuthenticator::new(accounts.with_retry(retry)).unwrap(),
        gmail: GmailConfig::default()
            .with_endpoint(gmail.endpoint())
            .with_retry(retry),
        calendar: my_mail_google::ServiceConfig::calendar(),
        contacts: my_mail_google::ServiceConfig::contacts(),
    };
    let mut world = World::new().await;
    assert!(world.bench.shared.google.set(google.clone()).is_ok());
    world.google = Some(google);
    (world, gmail)
}

/// The next card, past what is said of the list and of how far it is.
pub(super) async fn end(world: &mut World) -> AddingState {
    loop {
        match world.bench.next().await {
            Event::Adding(
                AddingState::Checking { .. } | AddingState::Saving | AddingState::LookingAtGmail,
            )
            | Event::Accounts(_)
            | Event::AccountRemoved(_)
            | Event::Status(_)
            | Event::Keyring(_) => {}
            Event::Adding(state) => return state,
            other => panic!("expected a card, got {other:?}"),
        }
    }
}

/// Types the address and stops at "How do you want to connect Gmail?".
pub(super) async fn how(world: &mut World) {
    world.start(TYPED);
    assert!(matches!(end(world).await, AddingState::Looking { .. }));
    assert_eq!(end(world).await, AddingState::HowGmail);
}

fn steps(problem: Option<ClientProblem>) -> AddingState {
    AddingState::OwnClient {
        address: TYPED.to_owned(),
        account: None,
        problem,
    }
}

pub(super) fn paste(world: &World, gmail: &FakeGmail) {
    let client = gmail.client();
    world.press(AddingCommand::PasteClient {
        id: client.id().to_owned(),
        secret: typed(client.expose_secret().unwrap()),
    });
}

/// Down to "Your Google client is ready".
async fn client(world: &mut World, gmail: &FakeGmail) {
    how(world).await;
    world.press(AddingCommand::UseOwnClient);
    assert_eq!(end(world).await, steps(None));
    paste(world, gmail);
    let ready = AddingState::ClientReady {
        client_id: gmail.client().id().to_owned(),
        account: None,
    };
    assert_eq!(end(world).await, ready);
}

/// The page the browser was sent to.
async fn page(world: &mut World) -> Url {
    let AddingState::AtGoogle {
        url,
        browser_failed: false,
    } = end(world).await
    else {
        panic!("expected the browser");
    };
    url.parse().unwrap()
}

/// Presses the button and gives the page; the user does nothing there yet.
pub(super) async fn go_to_google(world: &mut World) -> Url {
    world.bench.browser.will(&[Visit::Linger]);
    world.press(AddingCommand::SignInWithGoogle {
        window: ParentWindow::none(),
    });
    page(world).await
}

fn asked(url: &Url, what: &str) -> Option<String> {
    let mut pairs = url.query_pairs();
    pairs.find_map(|(name, value)| (name == what).then(|| value.into_owned()))
}

pub(super) async fn added(world: &mut World) -> (AccountSummary, LeftOut) {
    match end(world).await {
        AddingState::Added {
            account,
            asks_folders: false,
            left_out,
        } => (account, left_out),
        other => panic!("expected the account, got {other:?}"),
    }
}

pub(super) async fn renewed(world: &mut World) -> (AccountSummary, LeftOut) {
    match end(world).await {
        AddingState::Renewed { account, left_out } => (account, left_out),
        other => panic!("expected the account, got {other:?}"),
    }
}

pub(super) async fn add(world: &mut World, gmail: &FakeGmail) -> AccountId {
    client(world, gmail).await;
    let url = go_to_google(world).await;
    gmail.approve(&url).await;
    let (account, left_out) = added(world).await;
    assert!(left_out.is_nothing());
    account.id
}

pub(super) async fn trouble(world: &mut World) -> GoogleProblem {
    match end(world).await {
        AddingState::Google(problem) => problem,
        other => panic!("expected a problem, got {other:?}"),
    }
}

pub(super) fn identity(subject: &str) -> Identity {
    Identity::Google(subject.parse().unwrap())
}

fn secret(world: &World) -> AccountSecret {
    assert_eq!(world.bench.vault.secrets(), 1);
    world.bench.vault.secret(&identity(SUBJECT)).unwrap()
}

async fn can(world: &World, account: AccountId) -> Capabilities {
    let can = world.bench.records.store.capabilities(account).await;
    can.unwrap()
}

/// An account of the store whose sign-in is in the keyring, as after an earlier run.
pub(super) async fn put_in_store(
    world: &mut World,
    subject: &str,
    kept: AccountSecret,
) -> AccountId {
    let new = NewAccount {
        identity: identity(subject),
        address: SIGNED_IN.parse().unwrap(),
        display_name: DisplayName::new("Ada"),
        registration: AppRegistration::MyMail,
        access: NewAccess::Gmail,
        capabilities: Some(Capabilities::GMAIL),
        permissions: Permissions::default(),
        folders: ConfirmedFolders::default(),
    };
    let account = world.bench.records.store.add_account(new).await.unwrap();
    let vault = &world.bench.vault;
    crate::accounts::ports::Vault::save_secret(vault, &identity(subject), &kept)
        .await
        .unwrap();
    world.restart().await;
    account.id
}

#[tokio::test]
async fn an_app_password_adds_gmail() {
    let mut world = World::new().await;
    let names = ["imap.gmail.com", "smtp.gmail.com"];
    let acceptor = world.internet.root.server(&names);
    let mut imap = Mail::imap(Tls::First(acceptor.clone()));
    imap.user = TYPED;
    imap.password = "abcdefghijklmnop";
    imap.folders = world.imap.folders;
    let mut smtp = Mail::smtp(Tls::First(acceptor));
    smtp.user = TYPED;
    smtp.password = "abcdefghijklmnop";
    world.internet.mail(993, imap.clone()).await;
    world.internet.mail(465, smtp.clone()).await;
    for name in names {
        world.internet.here(name);
    }
    world.restart().await;

    how(&mut world).await;
    world.press(AddingCommand::UseAppPassword);
    let AddingState::Password(card) = world.state().await else {
        panic!("expected the steps");
    };
    assert_eq!(card.help.unwrap().title, "Gmail needs an app password");
    // As Google shows it.
    world.type_password("abcd efgh ijkl mnop");
    let (account, asks_folders) = world.added().await;
    assert!(!asks_folders);
    assert_eq!(account.address, TYPED);
    assert_eq!(account.server.as_deref(), Some("imap.gmail.com"));
    let rows = world.bench.rows().await;
    assert_eq!(rows[0].access, MailAccess::Imap);
    let kept = world.bench.vault.secret(&rows[0].identity).unwrap();
    let servers = world.bench.records.store.mail_servers(account.id).await;
    let servers = servers.unwrap().unwrap();
    let password = kept.for_incoming(servers.incoming()).unwrap();
    assert_eq!(password.expose_secret(), "abcdefghijklmnop");
    assert!(kept.google_client.is_none() && kept.refresh.is_none());
    let there = [(TYPED.to_owned(), "abcdefghijklmnop".to_owned())];
    assert_eq!(imap.sign_ins(), there);
    assert_eq!(smtp.sign_ins(), there);
}

#[tokio::test]
async fn an_own_client_adds_gmail_and_its_mail_comes() {
    let (mut world, gmail) = with_google().await;
    gmail.deliver_text("Bo <bo@example.org>", "One", "Hello");
    let mut hub = Hub::over(&world);
    client(&mut world, &gmail).await;
    let url = go_to_google(&mut world).await;
    assert_eq!(asked(&url, "login_hint").as_deref(), Some(TYPED));
    let scopes = asked(&url, "scope").unwrap();
    assert!(scopes.split(' ').any(|scope| scope == GMAIL.as_str()));
    world.nothing_was_kept().await;
    gmail.approve(&url).await;
    let (account, left_out) = added(&mut world).await;
    assert!(left_out.is_nothing());
    // The account that signed in counts.
    assert_eq!(account.address, SIGNED_IN);
    assert_eq!(account.display_name, "Ada Example");
    let rows = world.bench.rows().await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].access, MailAccess::Gmail);
    assert_eq!(rows[0].identity, identity(SUBJECT));
    let id = account.id;
    assert_eq!(can(&world, id).await, Capabilities::GMAIL);
    let allowed = world.bench.records.store.permissions(id).await.unwrap();
    assert!(allowed.iter().any(|one| one == GMAIL_SETTINGS.as_str()));
    let kept = secret(&world);
    assert!(!kept.has_outgoing());
    assert_eq!(kept.google_client.unwrap().id, gmail.client().id());
    hub.up_to_date(id).await;
    until_inbox_has(&world, id, 1).await;
    assert_eq!(can(&world, id).await, Capabilities::GMAIL);
    hub.stop().await;

    // After a restart the sign-in is read from the keyring, and a new token of Google's replaces the old one there.
    gmail.rotate_refresh_tokens();
    world.restart().await;
    gmail.deliver_text("Bo <bo@example.org>", "Two", "Hello again");
    let mut hub = Hub::over(&world);
    hub.up_to_date(id).await;
    until_inbox_has(&world, id, 2).await;
    let began = std::time::Instant::now();
    while !gmail.knows(&secret(&world).refresh.unwrap()) {
        assert!(began.elapsed() < super::support::PATIENCE);
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let client = secret(&world).google_client.unwrap();
    assert_eq!(client.id, gmail.client().id());
    assert!(client.secret.is_some());

    // Removed and stopped, nothing of it stays in the keyring.
    world.bench.send(Command::RemoveAccount { account: id });
    assert_eq!(world.bench.list().await.len(), 0);
    hub.stop().await;
    world.restart().await;
    world.bench.quiet().await;
    world.nothing_was_kept().await;
}

#[tokio::test]
async fn the_clients_file_is_read_and_a_wrong_one_named() {
    let (mut world, gmail) = with_google().await;
    let folder = tempfile::tempdir().unwrap();
    let file = |name: &str, text: &str| -> PathBuf {
        let path = folder.path().join(name);
        std::fs::write(&path, text).unwrap();
        path
    };
    let id = gmail.client().id().to_owned();
    let desktop = file(
        "desktop.json",
        &format!(r#"{{"installed":{{"client_id":"{id}","client_secret":"made-up"}}}}"#),
    );
    how(&mut world).await;
    // Not yet the card for it.
    world.press(AddingCommand::ReadClientFile(desktop.clone()));
    world.press(AddingCommand::UseOwnClient);
    assert_eq!(world.state().await, steps(None));
    let web = format!(r#"{{"web":{{"client_id":"{id}"}}}}"#);
    let large = format!(
        "{}{}",
        " ".repeat(64 * 1024),
        std::fs::read_to_string(&desktop).unwrap()
    );
    for (path, problem) in [
        (file("web.json", &web), ClientProblem::WebApplication),
        (
            file("service.json", r#"{"type":"service_account"}"#),
            ClientProblem::ServiceAccount,
        ),
        (file("other.txt", "hello"), ClientProblem::NotAClient),
        (file("large.json", &large), ClientProblem::NotAClient),
        (folder.path().join("missing"), ClientProblem::Unreadable),
        (folder.path().to_owned(), ClientProblem::NotAClient),
    ] {
        world.press(AddingCommand::ReadClientFile(path.clone()));
        assert_eq!(world.state().await, steps(Some(problem)), "{path:?}");
    }
    for (id, secret, problem) in [
        ("not an id", "made-up", ClientProblem::Id),
        (id.as_str(), "two words", ClientProblem::Secret),
    ] {
        world.press(AddingCommand::PasteClient {
            id: id.to_owned(),
            secret: typed(secret),
        });
        assert_eq!(world.state().await, steps(Some(problem)));
    }
    world.press(AddingCommand::ReadClientFile(desktop));
    assert!(matches!(
        world.state().await,
        AddingState::ClientReady { client_id, account: None } if client_id == id
    ));
    // "Change", and back to the simple way.
    world.press(AddingCommand::UseOwnClient);
    assert_eq!(world.state().await, steps(None));
    world.press(AddingCommand::UseAppPassword);
    assert!(matches!(world.state().await, AddingState::Password(_)));
    world.press(AddingCommand::UseOwnClient);
    assert_eq!(world.state().await, steps(None));
    world.nothing_was_kept().await;
}

#[tokio::test]
async fn what_was_left_unticked_can_be_asked_for_again() {
    let (mut world, gmail) = with_google().await;
    client(&mut world, &gmail).await;
    let url = go_to_google(&mut world).await;
    let mail = |scope: &str| scope == GMAIL.as_str() || !scope.starts_with("https://");
    gmail.approve_only(&url, mail).await;
    let (account, left_out) = added(&mut world).await;
    let everything = LeftOut {
        calendar: true,
        contacts: true,
        automatic_replies: true,
    };
    assert_eq!(left_out, everything);
    let now = can(&world, account.id).await;
    assert!(!(now.calendar || now.contacts || now.automatic_replies || now.server_rules));
    let before = secret(&world).refresh.unwrap();

    // The browser opens at once, and Google shows the boxes though it has an answer already.
    world.bench.browser.will(&[Visit::Linger]);
    world.press(AddingCommand::AskGoogleAgain {
        account: account.id,
        window: ParentWindow::none(),
    });
    let url = page(&mut world).await;
    assert!(asked(&url, "prompt").unwrap().contains("consent"));
    gmail.approve(&url).await;
    let (again, left_out) = renewed(&mut world).await;
    assert_eq!(again.id, account.id);
    assert!(left_out.is_nothing());
    assert_eq!(can(&world, account.id).await, Capabilities::GMAIL);
    let after = secret(&world).refresh.unwrap();
    assert_ne!(after.expose_secret(), before.expose_secret());
    assert_eq!(world.bench.rows().await.len(), 1);
}

#[tokio::test]
async fn without_the_mail_there_is_no_account() {
    let (mut world, gmail) = with_google().await;
    client(&mut world, &gmail).await;
    let url = go_to_google(&mut world).await;
    gmail
        .approve_only(&url, |scope| scope != GMAIL.as_str())
        .await;
    assert_eq!(trouble(&mut world).await, GoogleProblem::MailNotAllowed);
    world.nothing_was_kept().await;

    let url = go_to_google(&mut world).await;
    assert!(asked(&url, "prompt").unwrap().contains("consent"));
    gmail.decline(&url, "access_denied").await;
    assert_eq!(trouble(&mut world).await, GoogleProblem::Declined);

    let url = go_to_google(&mut world).await;
    gmail.decline(&url, "admin_policy_enforced").await;
    let client_id = gmail.client().id().to_owned();
    assert_eq!(
        trouble(&mut world).await,
        GoogleProblem::NeedsAdmin { client_id }
    );

    let url = go_to_google(&mut world).await;
    gmail.decline(&url, "org_internal").await;
    assert!(matches!(
        trouble(&mut world).await,
        GoogleProblem::ClientRefused { .. }
    ));

    let url = go_to_google(&mut world).await;
    gmail.fail("POST token", 9, Fault::status(400, "something_new"));
    gmail.approve(&url).await;
    assert!(matches!(
        trouble(&mut world).await,
        GoogleProblem::Other { .. }
    ));
    world.nothing_was_kept().await;
    // The client is still there: nothing is typed twice.
    let client_id = gmail.client().id().to_owned();
    let url = go_to_google(&mut world).await;
    assert_eq!(asked(&url, "client_id"), Some(client_id));
}

#[tokio::test]
async fn gmail_turned_off_is_looked_at_again_without_a_new_sign_in() {
    let (mut world, gmail) = with_google().await;
    client(&mut world, &gmail).await;
    let url = go_to_google(&mut world).await;
    gmail.fail("profile", 2, Fault::status(403, "accessNotConfigured"));
    gmail.approve(&url).await;
    let GoogleProblem::GmailOff { page } = trouble(&mut world).await else {
        panic!("expected the page to turn it on");
    };
    assert!(page.starts_with("https://console.cloud.google.com/"));
    world.nothing_was_kept().await;
    world.press(AddingCommand::TryAgain);
    assert_eq!(world.state().await, AddingState::LookingAtGmail);
    assert!(matches!(
        trouble(&mut world).await,
        GoogleProblem::GmailOff { .. }
    ));
    world.press(AddingCommand::TryAgain);
    let (account, _) = added(&mut world).await;
    assert_eq!(account.address, SIGNED_IN);
    assert_eq!(world.bench.browser.opened().len(), 1);
}

#[tokio::test]
async fn a_sign_in_that_ended_goes_on_with_the_same_client() {
    let (mut world, gmail) = with_google().await;
    let id = add(&mut world, &gmail).await;
    gmail.end_sign_in();
    world.restart().await;
    let mut hub = Hub::over(&world);
    hub.until(id, |status| status.activity == Activity::NeedsSignIn)
        .await;
    assert!(world.bench.list().await[0].needs_sign_in);

    world.bench.send(Command::SignInAgain {
        attempt: crate::SignInAttempt::default(),
        account: id,
        window: ParentWindow::none(),
    });
    let AddingState::ClientReady {
        client_id,
        account: Some(account),
    } = world.state().await
    else {
        panic!("expected the client");
    };
    assert_eq!((account.id, client_id.as_str()), (id, gmail.client().id()));
    // An account with an own client has no app password to go to by this card.
    world.press(AddingCommand::UseAppPassword);
    let url = go_to_google(&mut world).await;
    assert_eq!(asked(&url, "login_hint").as_deref(), Some(SIGNED_IN));
    gmail.approve(&url).await;
    let (account, _) = renewed(&mut world).await;
    assert_eq!(account.id, id);
    assert!(!account.needs_sign_in);
    gmail.deliver_text("Bo <bo@example.org>", "One", "Hello");
    hub.up_to_date(id).await;
    until_inbox_has(&world, id, 1).await;
    hub.stop().await;
}

#[tokio::test]
async fn somebody_else_signing_in_changes_nothing() {
    let (mut world, gmail) = with_google().await;
    let mut kept = AccountSecret::of_refresh_token(gmail.signed_in_before(&[GMAIL]));
    let client = gmail.client();
    kept.google_client = Some(my_mail_auth::GoogleClientSecret {
        id: client.id().to_owned(),
        secret: client.expose_secret().map(Into::into),
    });
    let before = kept.refresh.as_ref().unwrap().expose_secret().to_owned();
    let id = put_in_store(&mut world, "200000000000000000002", kept).await;
    world.bench.send(Command::SignInAgain {
        attempt: crate::SignInAttempt::default(),
        account: id,
        window: ParentWindow::none(),
    });
    assert!(matches!(
        world.state().await,
        AddingState::ClientReady { .. }
    ));
    let url = go_to_google(&mut world).await;
    gmail.approve(&url).await;
    let GoogleProblem::WrongAccount { expected } = trouble(&mut world).await else {
        panic!("expected the other account");
    };
    assert_eq!(expected.id, id);
    let other = identity("200000000000000000002");
    let now = world.bench.vault.secret(&other).unwrap().refresh.unwrap();
    assert_eq!(now.expose_secret(), before);
    assert_eq!(world.bench.vault.secrets(), 1);
    // The client stays for the next try.
    go_to_google(&mut world).await;
}

#[tokio::test]
async fn an_account_without_its_client_asks_for_one() {
    let (mut world, gmail) = with_google().await;
    let kept = AccountSecret::of_refresh_token(gmail.signed_in_before(&[GMAIL]));
    let id = put_in_store(&mut world, SUBJECT, kept).await;
    world.press(AddingCommand::AskGoogleAgain {
        account: id,
        window: ParentWindow::none(),
    });
    let AddingState::OwnClient {
        account: Some(account),
        problem: None,
        ..
    } = world.state().await
    else {
        panic!("expected the steps");
    };
    assert_eq!(account.id, id);
    paste(&world, &gmail);
    assert!(matches!(
        world.state().await,
        AddingState::ClientReady { .. }
    ));
    let url = go_to_google(&mut world).await;
    gmail.approve(&url).await;
    assert_eq!(renewed(&mut world).await.0.id, id);
    assert!(secret(&world).google_client.is_some());
    // One that is gone meanwhile has no card.
    world.bench.send(Command::RemoveAccount { account: id });
    world.bench.list().await;
    world.press(AddingCommand::AskGoogleAgain {
        account: id,
        window: ParentWindow::none(),
    });
    assert_eq!(end(&mut world).await, AddingState::AccountGone);
}

#[tokio::test]
async fn a_locked_keyring_holds_the_sign_in_and_the_client() {
    let (mut world, gmail) = with_google().await;
    client(&mut world, &gmail).await;
    let url = go_to_google(&mut world).await;
    world.bench.vault.set_door(Door::Locked);
    gmail.approve(&url).await;
    assert_eq!(end(&mut world).await, AddingState::KeyringLocked);
    world.nothing_was_kept().await;
    world.bench.vault.set_door(Door::Open);
    world.press(AddingCommand::Continue);
    let id = added(&mut world).await.0.id;
    assert_eq!(world.bench.browser.opened().len(), 1);

    world.bench.vault.set_door(Door::Locked);
    world.bench.send(Command::SignInAgain {
        attempt: crate::SignInAttempt::default(),
        account: id,
        window: ParentWindow::none(),
    });
    assert_eq!(end(&mut world).await, AddingState::KeyringLocked);
    world.press(AddingCommand::Continue);
    assert_eq!(end(&mut world).await, AddingState::KeyringLocked);
    world.bench.vault.set_door(Door::Open);
    world.press(AddingCommand::Continue);
    assert!(matches!(
        end(&mut world).await,
        AddingState::ClientReady { .. }
    ));
}

#[tokio::test]
async fn cancelling_closes_the_port_and_a_browser_that_stays_shut_is_told() {
    let (mut world, gmail) = with_google().await;
    client(&mut world, &gmail).await;
    world.bench.browser.will(&[Visit::Fail(2), Visit::Linger]);
    world.press(AddingCommand::SignInWithGoogle {
        window: ParentWindow::none(),
    });
    let url = page(&mut world).await;
    let AddingState::AtGoogle {
        browser_failed: true,
        ..
    } = world.state().await
    else {
        panic!("the browser did not open");
    };
    world.press(AddingCommand::OpenGooglePage {
        window: ParentWindow::none(),
    });
    assert_eq!(page(&mut world).await, url);
    assert_eq!(world.bench.browser.opened().len(), 2);
    let redirect: Url = asked(&url, "redirect_uri").unwrap().parse().unwrap();
    let port = redirect.port().unwrap();
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_ok()
    );

    world.press(AddingCommand::Cancel);
    assert_eq!(world.state().await, AddingState::Idle);
    let began = std::time::Instant::now();
    while tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .is_ok()
    {
        assert!(began.elapsed() < super::support::PATIENCE, "still open");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    world.bench.quiet().await;
    world.nothing_was_kept().await;
}

#[tokio::test]
async fn without_a_network_the_sign_in_is_kept_and_goes_on_once() {
    let (mut world, gmail) = with_google().await;
    client(&mut world, &gmail).await;
    world.bench.network.send_replace(Connectivity::Offline);
    let url = go_to_google(&mut world).await;
    // A lost connection is told at once, not tried again behind it.
    gmail.fail("profile", 1, Fault::LostRequest);
    gmail.approve(&url).await;
    let offline = AddingState::Offline {
        retries_when_online: true,
    };
    assert_eq!(end(&mut world).await, offline);
    world.bench.network.send_replace(Connectivity::Online);
    assert_eq!(added(&mut world).await.0.address, SIGNED_IN);
    assert_eq!(world.bench.browser.opened().len(), 1);
}

#[tokio::test]
async fn an_account_that_is_here_is_not_added_twice() {
    let (mut world, gmail) = with_google().await;
    let id = add(&mut world, &gmail).await;
    let before = secret(&world).refresh.unwrap();
    client(&mut world, &gmail).await;
    let url = go_to_google(&mut world).await;
    gmail.approve(&url).await;
    let AddingState::AlreadyAdded { existing } = end(&mut world).await else {
        panic!("expected the account that is here");
    };
    assert_eq!(existing.id, id);
    // The new sign-in counts from now on.
    let after = secret(&world).refresh.unwrap();
    assert_ne!(after.expose_secret(), before.expose_secret());
    assert_eq!(world.bench.rows().await.len(), 1);

    // Removed a moment ago, it comes back as it was.
    world.bench.send(Command::RemoveAccount { account: id });
    assert_eq!(world.bench.list().await.len(), 0);
    client(&mut world, &gmail).await;
    let url = go_to_google(&mut world).await;
    gmail.approve(&url).await;
    assert_eq!(added(&mut world).await.0.id, id);
    assert_eq!(world.bench.rows().await.len(), 1);
}

/// Puts Gmail's two servers up where an address is checked, for `address`.
pub(super) async fn gmails_servers(world: &mut World, address: &'static str) {
    let names = ["imap.gmail.com", "smtp.gmail.com"];
    let acceptor = world.internet.root.server(&names);
    let mut imap = Mail::imap(Tls::First(acceptor.clone()));
    imap.user = address;
    imap.folders = world.imap.folders;
    let mut smtp = Mail::smtp(Tls::First(acceptor));
    smtp.user = address;
    world.internet.mail(993, imap).await;
    world.internet.mail(465, smtp).await;
    for name in names {
        world.internet.here(name);
    }
    world.restart().await;
}

/// `address` at Gmail's servers, with a password.
pub(super) async fn with_password(world: &mut World, address: &str) {
    let fields = |host: &str, port: &str| ServerFields {
        host: host.to_owned(),
        port: port.to_owned(),
        encryption: Encryption::Tls,
        user: address.to_owned(),
    };
    let servers = TypedServers {
        incoming: fields("imap.gmail.com", "993"),
        password: typed(PASSWORD),
        outgoing: fields("smtp.gmail.com", "465"),
        outgoing_password: None,
    };
    world.start(address);
    world.press(AddingCommand::EnterServers);
    assert!(matches!(end(world).await, AddingState::Looking { .. }));
    assert!(matches!(end(world).await, AddingState::ByHand { .. }));
    world.press(AddingCommand::UseServers(Box::new(servers)));
}

#[tokio::test]
async fn one_mailbox_is_not_here_both_ways() {
    let (mut world, gmail) = with_google().await;
    gmails_servers(&mut world, SIGNED_IN).await;

    // First with a password, then with the client.
    with_password(&mut world, SIGNED_IN).await;
    let id = added(&mut world).await.0.id;
    client(&mut world, &gmail).await;
    let url = go_to_google(&mut world).await;
    gmail.approve(&url).await;
    let AddingState::AlreadyAdded { existing } = end(&mut world).await else {
        panic!("expected the account that is here");
    };
    assert_eq!(existing.id, id);
    assert_eq!(world.bench.rows().await.len(), 1);
    assert_eq!(world.bench.vault.secrets(), 1);

    // And the other way round.
    world.bench.send(Command::RemoveAccount { account: id });
    assert_eq!(world.bench.list().await.len(), 0);
    let id = add(&mut world, &gmail).await;
    world.start(SIGNED_IN);
    let AddingState::AlreadyAdded { existing } = end(&mut world).await else {
        panic!("expected the account that is here");
    };
    assert_eq!(existing.id, id);
}

#[tokio::test]
async fn what_cannot_be_written_says_so() {
    let (mut world, gmail) = with_google().await;
    client(&mut world, &gmail).await;
    let url = go_to_google(&mut world).await;
    world.bench.vault.fail(Op::Save, failed());
    gmail.approve(&url).await;
    assert!(matches!(
        end(&mut world).await,
        AddingState::Local {
            problem: LocalProblem::Keyring,
            ..
        }
    ));
    world.nothing_was_kept().await;
    let id = add(&mut world, &gmail).await;
    world
        .bench
        .records
        .fail(Call::SetGranted, StoreError::Closed);
    world.bench.browser.will(&[Visit::Linger]);
    world.press(AddingCommand::AskGoogleAgain {
        account: id,
        window: ParentWindow::none(),
    });
    let url = page(&mut world).await;
    gmail.approve(&url).await;
    assert!(matches!(
        end(&mut world).await,
        AddingState::Local {
            problem: LocalProblem::Storage,
            ..
        }
    ));
    assert!(matches!(
        world.bench.rows().await.as_slice(),
        [one] if one.id == id
    ));
}

#[tokio::test]
async fn the_directory_is_asked_for_when_it_is_first_searched() {
    let (mut world, gmail) = with_google().await;
    let account = add(&mut world, &gmail).await;
    world.bench.permissions();
    let allow = Command::Permission(PermissionCommand::Allow {
        attempt: crate::SignInAttempt::default(),
        account,
        permission: Permission::Directory,
        window: ParentWindow::none(),
    });
    // The user closes the page at first.
    for says_yes in [false, true] {
        world.bench.browser.will(&[Visit::Linger]);
        world.bench.send(allow.clone());
        let url = page(&mut world).await;
        let scope = asked(&url, "scope").unwrap();
        assert!(scope.contains("directory.readonly"), "{scope}");
        assert!(!scope.contains("calendar.calendars"), "only that: {scope}");
        if says_yes {
            gmail.approve(&url).await;
            assert!(renewed(&mut world).await.1.is_nothing());
        } else {
            world.press(AddingCommand::Cancel);
            assert_eq!(end(&mut world).await, AddingState::Idle);
            assert_eq!(world.bench.permissions(), []);
        }
    }
    let told = world.bench.permissions();
    assert_eq!(told.len(), 1);
    for (permission, state) in [
        (Permission::Directory, PermissionState::Allowed),
        (Permission::Calendars, PermissionState::Allowed),
        (Permission::Contacts, PermissionState::Allowed),
        (Permission::MailSettings, PermissionState::Allowed),
        (Permission::OwnCalendars, PermissionState::Needed),
        (Permission::SharedCalendars, PermissionState::Needed),
        (Permission::CalendarSettings, PermissionState::Needed),
    ] {
        assert_eq!(told[0].state(permission), state, "{permission:?}");
    }
    // Now it is there: no page.
    world.bench.send(allow);
    world.bench.quiet().await;
    assert_eq!(world.bench.permissions(), told);
}

#[tokio::test]
async fn removing_takes_the_sign_in_and_the_client_out_of_the_keyring() {
    let (mut world, gmail) = with_google().await;
    let account = add(&mut world, &gmail).await;
    assert!(secret(&world).google_client.is_some());
    world.bench.send(Command::RemoveAccount { account });
    world.bench.send(Command::FinishRemovingAccount { account });
    until("the entry is gone", async || {
        world.bench.vault.secrets() == 0
    })
    .await;
    until("the row is gone", async || {
        world.bench.rows().await.is_empty()
    })
    .await;
}
