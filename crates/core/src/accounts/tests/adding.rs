//! Adding an account by its address, from what is typed to the account in the database, against a name server, a web server
//! and two mail servers on this computer: every card of `docs/DESIGN.md` §3.32 to 3.34 that is not Google's own client.

use std::fmt::Write as _;
use std::time::Duration;

use my_mail_discover::{AddressProblem, Discoverer, Limits, Outcome, Problem, TestNetwork};
use my_mail_imap::ImapServer;
use my_mail_model::{AccountKind, Encryption, Identity, MailAccess, Origin};
use my_mail_net::{Fingerprint, Host, TlsClient};
use my_mail_store::StoreError;
use my_mail_sync::Connectivity;
use secrecy::ExposeSecret as _;

use super::internet::{Authority, Internet, Mail, PASSWORD, Page, Tls, settings_file};
use super::support::{Bench, Call, Door, Op, Person, failed, unavailable};
use crate::accounts::manager::{Input, adding::Step};
use crate::accounts::tokens::{Davs, Google, Shared};
use crate::accounts::{
    AddingCommand, AddingState, CheckFailure, CheckStep, FieldProblems, LocalProblem,
    MailServerNames, ParentWindow, PasswordCard, ServerFields, ServerName, SignInState,
    TypedPassword, TypedServers,
};
use crate::{Command, Event};

pub(super) const ANN: &str = "ann@example.org";
pub(super) const FILE: &str = "autoconfig.example.org/mail/config-v1.1.xml";
/// The mail servers the domain's own file names.
pub(super) const HOST: &str = "mail.example.net";

/// A manager with an internet in which `example.org` has its mail at `mail.example.net`.
pub(super) struct World {
    pub(super) bench: Bench,
    pub(super) internet: Internet,
    pub(super) imap: Mail,
    pub(super) smtp: Mail,
    /// How Google is reached, once a test has one.
    pub(super) google: Option<Google>,
    /// Where Gmail's mail server is, for a test that needs its mail.
    pub(super) gmail_imap: Option<ImapServer>,
    /// Who has calendars and contacts, once a test has somebody.
    pub(super) dav: Option<Davs>,
    /// The servers of the last card that had some: what is typed is for them.
    shown: MailServerNames,
}

fn no_servers() -> MailServerNames {
    let none = ServerName {
        before: String::new(),
        domain: String::new(),
    };
    MailServerNames {
        incoming: none.clone(),
        outgoing: none,
    }
}

/// Every folder with its role.
const NAMED: &str = "* LIST () \"/\" INBOX\r\n* LIST (\\Sent) \"/\" Sent\r\n\
                     * LIST (\\Drafts) \"/\" Drafts\r\n* LIST (\\Trash) \"/\" Trash\r\n\
                     * LIST (\\Junk) \"/\" Junk\r\n";

impl World {
    pub(super) async fn new() -> Self {
        Self::with(|_, _| {}).await
    }

    pub(super) async fn with(change: impl FnOnce(&mut Mail, &mut Mail)) -> Self {
        let mut internet = Internet::new().await;
        let acceptor = internet.root.server(&[HOST, "localhost"]);
        let mut imap = Mail::imap(Tls::First(acceptor.clone()));
        imap.user = "ann";
        imap.folders = NAMED;
        let mut smtp = Mail::smtp(Tls::Later(acceptor));
        change(&mut imap, &mut smtp);
        internet.mail(993, imap.clone()).await;
        internet.mail(587, smtp.clone()).await;
        internet.here(HOST);
        internet.page(FILE, Page::File(settings_file(HOST, HOST)));
        let world = Self {
            bench: Bench::start().await,
            internet,
            imap,
            smtp,
            google: None,
            gmail_imap: None,
            dav: None,
            shown: no_servers(),
        };
        world.connect(&world.bench).await;
        world
    }

    /// Gives the manager this internet.
    async fn connect(&self, bench: &Bench) {
        self.prepare(&bench.shared, self.discoverer().await);
    }

    async fn discoverer(&self) -> Discoverer {
        let network = TestNetwork {
            dns: self.internet.dns,
            ports: self.internet.ports.clone(),
            root: self.internet.root.der.clone(),
        };
        let mut limits = Limits::default();
        limits.look = Duration::from_secs(60);
        limits.open = Duration::from_secs(60);
        limits.sign_in = Duration::from_secs(60);
        Discoverer::for_tests(network, limits).await.unwrap()
    }

    fn prepare<V>(&self, shared: &Shared<V>, discoverer: Discoverer) {
        assert!(shared.discoverer.set(discoverer).is_ok());
        let tls = TlsClient::trusting(&self.internet.root.der).unwrap();
        assert!(shared.tls.set(tls).is_ok());
        if let Some(dav) = &self.dav {
            assert!(shared.davs.set(dav.clone()).is_ok());
        }
        if let Some(server) = &self.gmail_imap {
            assert!(shared.gmail_imap.set(server.clone()).is_ok());
        }
        if let Some(google) = &self.google {
            assert!(shared.google.set(google.clone()).is_ok());
        }
    }

    /// The manager stops and starts again, over the same database and keyring.
    pub(super) async fn restart(&mut self) {
        let discoverer = self.discoverer().await;
        let placeholder = Bench::start().await;
        let bench = std::mem::replace(&mut self.bench, placeholder);
        let bench = bench
            .restart_prepared(|shared| self.prepare(shared, discoverer))
            .await;
        self.bench = bench;
    }

    /// Another manager, which sees the servers that were put up since.
    async fn renew(&mut self) {
        self.bench = Bench::start().await;
        self.connect(&self.bench).await;
    }

    pub(super) fn press(&self, command: AddingCommand) {
        self.bench.send(Command::Adding(command));
    }

    pub(super) fn start(&self, address: &str) {
        self.press(AddingCommand::Start {
            attempt: crate::SignInAttempt::default(),
            address: address.to_owned(),
            window: ParentWindow::none(),
        });
    }

    pub(super) fn type_password(&self, password: &str) {
        self.press(AddingCommand::SignIn {
            servers: self.shown.clone(),
            password: typed(password),
        });
    }

    /// The user reads the card.
    pub(super) fn saw(&mut self, state: &AddingState) {
        match state {
            AddingState::Password(card) => self.shown = card.servers.clone(),
            AddingState::Failed(failure) => self.shown = failure.servers.clone(),
            _ => {}
        }
    }

    pub(super) async fn state(&mut self) -> AddingState {
        match self.bench.next().await {
            Event::Adding(state) => {
                self.saw(&state);
                state
            }
            other => panic!("expected a card, got {other:?}"),
        }
    }

    /// Looks `ANN` up and stops at the card for the password.
    async fn find(&mut self) -> PasswordCard {
        self.start(ANN);
        assert_eq!(self.state().await, looking());
        match self.state().await {
            AddingState::Password(card) => card,
            other => panic!("expected the password, got {other:?}"),
        }
    }

    /// The states of a check, down to the one that ends it.
    pub(super) async fn checked(&mut self) -> AddingState {
        loop {
            match self.state().await {
                AddingState::Checking { .. } => {}
                other => return other,
            }
        }
    }

    pub(super) async fn failed(&mut self) -> CheckFailure {
        match self.checked().await {
            AddingState::Failed(failure) => *failure,
            other => panic!("expected a failure, got {other:?}"),
        }
    }

    /// The account comes into the list and the card says so.
    pub(super) async fn added(&mut self) -> (crate::AccountSummary, bool) {
        assert_eq!(self.checked().await, AddingState::Saving);
        let count = self.bench.list().await.len();
        self.bench.count(count).await;
        match self.state().await {
            AddingState::Added {
                account,
                asks_folders,
                left_out,
            } => {
                assert!(left_out.is_nothing());
                (account, asks_folders)
            }
            other => panic!("expected the account, got {other:?}"),
        }
    }

    pub(super) async fn nothing_was_kept(&self) {
        assert_eq!(self.bench.rows().await.len(), 0);
        assert_eq!(self.bench.vault.secrets(), 0);
    }
}

pub(super) fn typed(password: &str) -> TypedPassword {
    TypedPassword::new(password.to_owned())
}

fn looking() -> AddingState {
    AddingState::Looking {
        domain: "example.org".to_owned(),
    }
}

fn fields(host: &str, port: &str, encryption: Encryption, user: &str) -> ServerFields {
    ServerFields {
        host: host.to_owned(),
        port: port.to_owned(),
        encryption,
        user: user.to_owned(),
    }
}

pub(super) fn servers(host: &str) -> TypedServers {
    TypedServers {
        incoming: fields(host, "993", Encryption::Tls, "ann"),
        password: typed(PASSWORD),
        outgoing: fields(host, "587", Encryption::StartTls, ANN),
        outgoing_password: Some(typed(PASSWORD)),
    }
}

#[tokio::test]
async fn an_account_is_added_from_its_address_alone() {
    let mut world = World::new().await;
    let card = world.find().await;
    assert_eq!(card.address, ANN);
    assert_eq!(card.place, "example.net");
    assert_eq!(card.help, None);
    // The domain says so, which could be forged: the names are shown before a password is typed.
    let confirm = card.confirm.unwrap();
    assert!(confirm.is_elsewhere);
    assert_eq!(confirm.incoming.before, "mail.");
    assert_eq!(confirm.outgoing.domain, "example.net");
    world.nothing_was_kept().await;

    world.type_password(PASSWORD);
    let mut lines = Vec::new();
    let end = loop {
        match world.state().await {
            AddingState::Checking { place, steps } => {
                assert_eq!(place, "example.net");
                lines.push([
                    steps.encrypted,
                    steps.incoming,
                    steps.outgoing,
                    steps.folders,
                ]);
            }
            other => break other,
        }
    };
    let (dot, spin, done) = (CheckStep::Waiting, CheckStep::Running, CheckStep::Done);
    assert_eq!(
        lines,
        [
            [spin, dot, dot, dot],
            [done, spin, dot, dot],
            [done, done, spin, dot],
            [done, done, done, spin],
        ]
    );
    assert_eq!(end, AddingState::Saving);
    let list = world.bench.list().await;
    world.bench.count(1).await;
    let AddingState::Added {
        account,
        asks_folders,
        left_out,
    } = world.state().await
    else {
        panic!("not added");
    };
    assert_eq!(list, std::slice::from_ref(&account));
    assert!(!asks_folders && left_out.is_nothing());
    assert_eq!(account.address, ANN);
    assert_eq!(account.kind, AccountKind::MailServer);
    assert_eq!(account.server.as_deref(), Some(HOST));
    assert!(!account.needs_sign_in);

    let rows = world.bench.rows().await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].access, MailAccess::Imap);
    assert!(!rows[0].removal_pending);
    let kept = world.bench.records.store.mail_servers(account.id).await;
    let kept = kept.unwrap().unwrap();
    // A stranger named them, at every later start too.
    assert_eq!(kept.origin(), Origin::Website);
    assert_eq!(
        (kept.incoming().host(), kept.incoming().login()),
        (HOST, "ann")
    );
    assert_eq!(
        (kept.outgoing().login(), kept.outgoing().port()),
        (ANN, 587)
    );
    assert_eq!(rows[0].identity, Identity::Mailbox(kept.mailbox()));
    let secret = world.bench.vault.secret(&rows[0].identity).unwrap();
    let password = secret.for_incoming(kept.incoming()).unwrap();
    assert_eq!(password.expose_secret(), PASSWORD);
    assert!(!secret.has_outgoing() && secret.refresh.is_none());

    // It is there after a restart, and gone with its password when it is removed.
    let World {
        bench,
        internet: _internet,
        ..
    } = world;
    let mut bench = bench.restart().await;
    assert_eq!(bench.initial, std::slice::from_ref(&account));
    bench.send(Command::RemoveAccount {
        account: account.id,
    });
    assert_eq!(bench.list().await.len(), 0);
    bench.count(0).await;
    assert!(matches!(bench.next().await, Event::AccountRemoved(_)));
    let (dir, vault, _) = bench.stop().await;
    assert_eq!(vault.secrets(), 0);
    drop(dir);
}

#[tokio::test]
async fn an_address_that_cant_be_right_is_said_at_once() {
    let mut world = World::new().await;
    world.start("ann@example");
    assert_eq!(
        world.state().await,
        AddingState::BadAddress(AddressProblem::NoEnding)
    );
    world.start("ann");
    assert!(matches!(world.state().await, AddingState::BadAddress(_)));
    world.bench.quiet().await;
    assert_eq!(world.internet.state().questions.len(), 0);
}

#[tokio::test]
async fn a_microsoft_address_goes_to_the_browser_with_its_name() {
    let mut world = World::new().await;
    world
        .internet
        .mail_server("example.org", 10, "example-org.mail.protection.outlook.com");
    world.bench.platform.signs_in(&Person::work(1));
    world.start(ANN);
    assert_eq!(world.state().await, looking());
    assert_eq!(
        world.state().await,
        AddingState::Microsoft {
            domain: "example.org".to_owned()
        }
    );
    let SignInState::WaitingForBrowser { url } = world.bench.state().await else {
        panic!("no browser");
    };
    assert!(url.contains("login_hint=ann%40example.org"), "{url}");
    assert_eq!(world.bench.state().await, SignInState::Finishing);
    world.bench.list().await;
    world.bench.count(1).await;
    assert!(matches!(
        world.bench.state().await,
        SignInState::SignedIn { .. }
    ));
}

#[tokio::test]
async fn gmail_asks_how_and_shows_its_steps() {
    let mut world = World::new().await;
    world.start("ann@gmail.com");
    assert!(matches!(world.state().await, AddingState::Looking { .. }));
    assert_eq!(world.state().await, AddingState::HowGmail);
    // Another card's button does nothing.
    world.type_password(PASSWORD);
    world.press(AddingCommand::UseAppPassword);
    let AddingState::Password(card) = world.state().await else {
        panic!("no card");
    };
    assert_eq!(card.place, "Gmail");
    assert_eq!(card.help.unwrap().title, "Gmail needs an app password");
    assert_eq!(card.confirm, None);
    // Known from inside my-mail: nobody was asked.
    assert_eq!(world.internet.state().questions.len(), 0);
}

#[tokio::test]
async fn an_app_password_is_kept_without_its_spaces() {
    let mut world = World::with(|imap, smtp| {
        for server in [imap, smtp] {
            server.user = "ann@icloud.com";
            server.password = "abcd-efgh-ijkl-mnop";
        }
    })
    .await;
    world.internet.here("imap.mail.me.com");
    world.internet.here("smtp.mail.me.com");
    let acceptor = world
        .internet
        .root
        .server(&["imap.mail.me.com", "smtp.mail.me.com"]);
    let mut imap = world.imap.clone();
    imap.tls = Tls::First(acceptor.clone());
    let mut smtp = world.smtp.clone();
    smtp.tls = Tls::Later(acceptor);
    world.internet.mail(993, imap).await;
    world.internet.mail(587, smtp).await;
    world.renew().await;

    world.start("ann@icloud.com");
    assert!(matches!(world.state().await, AddingState::Looking { .. }));
    let AddingState::Password(card) = world.state().await else {
        panic!("no card");
    };
    assert_eq!(card.help.unwrap().label, "App-specific password");
    // An empty field says nothing.
    world.type_password("");
    // One's own password is known by its form, and is not kept.
    world.type_password("my own password");
    let failure = world.failed().await;
    assert_eq!(
        failure.incoming.unwrap().problem,
        Problem::AppPasswordNeeded
    );
    assert!(!failure.keeps_password);
    world.press(AddingCommand::TryAgain);
    assert!(matches!(world.state().await, AddingState::Password(_)));
    world.type_password(" abcd-efgh-ijkl-mnop ");
    let (account, _) = world.added().await;
    let rows = world.bench.rows().await;
    let secret = world.bench.vault.secret(&rows[0].identity).unwrap();
    let kept = world.bench.records.store.mail_servers(account.id).await;
    let kept = kept.unwrap().unwrap();
    let password = secret.for_incoming(kept.incoming()).unwrap();
    assert_eq!(password.expose_secret(), "abcd-efgh-ijkl-mnop");
    assert_eq!(account.server.as_deref(), Some("imap.mail.me.com"));
}

#[tokio::test]
async fn a_wrong_password_is_forgotten_and_typed_again() {
    let mut world = World::new().await;
    world.find().await;
    world.type_password("wrong");
    let failure = world.failed().await;
    let trouble = failure.incoming.unwrap();
    assert_eq!(trouble.problem, Problem::WrongPassword);
    assert_eq!(
        (trouble.server.domain.as_str(), trouble.port),
        ("example.net", 993)
    );
    assert!(trouble.details.contains("Authentication failed"));
    assert!(!trouble.details.contains("wrong"), "{}", trouble.details);
    assert_eq!(failure.outgoing, None);
    assert!(!failure.keeps_password && !failure.can_read);
    // Outgoing mail was not tried with it.
    assert_eq!(world.smtp.sign_ins(), []);
    world.nothing_was_kept().await;
    world.press(AddingCommand::TryAgain);
    assert!(matches!(world.state().await, AddingState::Password(_)));
    world.type_password(PASSWORD);
    world.added().await;
}

#[tokio::test]
async fn an_account_that_can_only_read_is_not_added() {
    let mut world = World::with(|_, smtp| smtp.user = "somebody").await;
    world.find().await;
    world.type_password(PASSWORD);
    let failure = world.failed().await;
    assert!(failure.can_read);
    assert_eq!(failure.outgoing.unwrap().problem, Problem::WrongPassword);
    world.nothing_was_kept().await;
}

#[tokio::test]
async fn folders_that_cant_be_read_keep_an_account_out() {
    for (folders, is_added) in [
        ("", false),
        (
            "* LIST () \"/\" INBOX\r\n* LIST (\\Sent) \"/\" Sent\r\n",
            true,
        ),
    ] {
        let mut world = World::with(|imap, _| imap.folders = folders).await;
        world.find().await;
        world.type_password(PASSWORD);
        if is_added {
            let (_, asks_folders) = world.added().await;
            assert!(asks_folders, "the server says only where sent mail is");
        } else {
            let failure = world.failed().await;
            assert_eq!(failure.incoming.unwrap().problem, Problem::Refused);
            world.nothing_was_kept().await;
        }
    }
}

#[tokio::test]
async fn nothing_found_leads_to_thunderbirds_list_or_the_fields() {
    let mut world = World::new().await;
    world.internet.page(FILE, Page::Status(404));
    world
        .internet
        .page("v1.ispdb.net/example.org", Page::Status(404));
    world.start(ANN);
    assert_eq!(world.state().await, looking());
    let not_found = |asked_thunderbird| AddingState::NotFound {
        domain: "example.org".to_owned(),
        asked_thunderbird,
    };
    assert_eq!(world.state().await, not_found(false));
    let was_asked = |world: &World| {
        let state = world.internet.state();
        state
            .requests
            .iter()
            .any(|request| request.contains("ispdb"))
    };
    assert!(!was_asked(&world), "only the button may");
    world.press(AddingCommand::AskThunderbird);
    assert_eq!(world.state().await, looking());
    assert_eq!(world.state().await, not_found(true));
    assert!(was_asked(&world));

    world.press(AddingCommand::EnterServers);
    let AddingState::ByHand {
        incoming,
        outgoing,
        is_inside_network,
        ..
    } = world.state().await
    else {
        panic!("no fields");
    };
    assert_eq!(incoming, fields("", "993", Encryption::Tls, ANN));
    assert_eq!(outgoing, fields("", "465", Encryption::Tls, ANN));
    assert!(!is_inside_network);

    world.press(AddingCommand::UseServers(Box::new(servers("localhost"))));
    let (account, _) = world.added().await;
    let kept = world.bench.records.store.mail_servers(account.id).await;
    let kept = kept.unwrap().unwrap();
    assert_eq!(kept.origin(), Origin::Typed);
    assert_eq!(kept.outgoing().login(), ANN);
    let secret = world.bench.vault.secret(&kept.mailbox().into()).unwrap();
    assert!(secret.has_outgoing());
    let password = secret.for_outgoing(kept.outgoing()).unwrap();
    assert_eq!(password.expose_secret(), PASSWORD);
}

#[tokio::test]
async fn fields_that_cant_be_right_are_named() {
    let mut world = World::new().await;
    world.start(ANN);
    world.press(AddingCommand::EnterServers);
    assert_eq!(world.state().await, looking());
    assert!(matches!(world.state().await, AddingState::ByHand { .. }));
    // What was still being looked for is given up.
    world.bench.quiet().await;
    let mut wrong = servers("two words");
    wrong.incoming.port = "0".to_owned();
    wrong.password = typed("");
    wrong.outgoing = fields(HOST, "99999", Encryption::Tls, " ");
    world.press(AddingCommand::UseServers(Box::new(wrong.clone())));
    let AddingState::BadServers { incoming, outgoing } = world.state().await else {
        panic!("not said");
    };
    let all = FieldProblems {
        host: true,
        port: true,
        user: false,
        password: true,
    };
    assert_eq!(incoming, all);
    assert_eq!(
        outgoing,
        FieldProblems {
            host: false,
            user: true,
            password: false,
            ..all
        }
    );
    // With the same name and password nothing of its own is missing.
    wrong.outgoing.port = "587".to_owned();
    wrong.outgoing_password = None;
    world.press(AddingCommand::UseServers(Box::new(wrong)));
    assert_eq!(
        world.state().await,
        AddingState::BadServers {
            incoming: all,
            outgoing: FieldProblems::default(),
        }
    );
    assert_eq!(world.imap.sign_ins(), []);
}

#[tokio::test]
async fn a_server_inside_the_network_is_never_asked_on_a_domains_word() {
    let mut world = World::new().await;
    world
        .internet
        .page(FILE, Page::File(settings_file("in.example.org", HOST)));
    world.internet.address("in.example.org", [10, 0, 0, 7]);
    world.start(ANN);
    assert_eq!(world.state().await, looking());
    let AddingState::InsideNetwork {
        incoming, outgoing, ..
    } = world.state().await
    else {
        panic!("not said");
    };
    assert_eq!(incoming.unwrap().before, "in.");
    assert_eq!(outgoing, None);
    world.press(AddingCommand::EnterServers);
    let AddingState::ByHand {
        incoming,
        is_inside_network,
        ..
    } = world.state().await
    else {
        panic!("no fields");
    };
    assert_eq!(incoming.host, "in.example.org");
    assert!(is_inside_network);
    assert_eq!(world.imap.sign_ins(), []);
}

#[tokio::test]
async fn a_name_that_moves_into_the_network_is_not_followed() {
    let mut world = World::new().await;
    world.find().await;
    world.internet.address(HOST, [192, 168, 0, 9]);
    world.type_password(PASSWORD);
    let failure = world.failed().await;
    assert_eq!(failure.incoming.unwrap().problem, Problem::PrivateServer);
    assert!(failure.keeps_password);
    assert_eq!(world.imap.sign_ins(), []);
    world.press(AddingCommand::EnterServers);
    let AddingState::ByHand {
        is_inside_network, ..
    } = world.state().await
    else {
        panic!("no fields");
    };
    assert!(is_inside_network);
}

#[tokio::test]
async fn a_password_goes_only_to_the_servers_of_its_card() {
    let mut world = World::new().await;
    let card = world.find().await;
    let other = Host::new("mail.example.com").unwrap();
    for servers in [
        MailServerNames {
            incoming: ServerName::of_host(&other),
            ..card.servers.clone()
        },
        MailServerNames {
            outgoing: ServerName::of_host(&other),
            ..card.servers.clone()
        },
    ] {
        world.press(AddingCommand::SignIn {
            servers,
            password: typed(PASSWORD),
        });
        assert_eq!(world.state().await, AddingState::Password(card.clone()));
    }
    assert_eq!(world.imap.sign_ins(), []);
    world.type_password(PASSWORD);
    world.added().await;
}

#[tokio::test]
async fn the_name_the_server_proves_is_used_on_the_users_word() {
    let mut world = World::new().await;
    world
        .internet
        .page(FILE, Page::File(settings_file("imap.example.net", HOST)));
    world.internet.here("imap.example.net");
    world.find().await;
    world.type_password(PASSWORD);
    let failure = world.failed().await;
    let Problem::OtherName {
        offer: Some(name), ..
    } = failure.incoming.unwrap().problem
    else {
        panic!("no other name");
    };
    assert_eq!(name.as_str(), HOST);
    assert!(failure.keeps_password);
    // Only the button that was offered does something.
    world.press(AddingCommand::TrustProgram(Fingerprint::of(b"other")));
    let unseen = Host::new("other.example.net").unwrap();
    world.press(AddingCommand::UseOfferedName(unseen));
    world.press(AddingCommand::UseOfferedName(name));
    let (account, _) = world.added().await;
    assert_eq!(account.server.as_deref(), Some(HOST));
    let kept = world.bench.records.store.mail_servers(account.id).await;
    assert_eq!(kept.unwrap().unwrap().origin(), Origin::Website);
}

#[tokio::test]
async fn a_program_on_this_computer_is_trusted_by_its_fingerprint() {
    let own = Authority::new("A program here").server(&["127.0.0.1"]);
    let mut world = World::with(|imap, smtp| {
        imap.tls = Tls::First(own.clone());
        smtp.tls = Tls::Later(own);
    })
    .await;
    world.start(ANN);
    world.press(AddingCommand::EnterServers);
    assert_eq!(world.state().await, looking());
    assert!(matches!(world.state().await, AddingState::ByHand { .. }));
    world.press(AddingCommand::UseServers(Box::new(servers("127.0.0.1"))));
    let failure = world.failed().await;
    let Problem::LocalProgram { fingerprint } = failure.incoming.unwrap().problem else {
        panic!("not a program");
    };
    assert_eq!(world.imap.sign_ins(), []);
    // Another certificate than the one that was compared is not trusted.
    world.press(AddingCommand::TrustProgram(Fingerprint::of(b"other")));
    world.press(AddingCommand::TrustProgram(fingerprint));
    let (account, _) = world.added().await;
    let kept = world.bench.records.store.mail_servers(account.id).await;
    let kept = kept.unwrap().unwrap();
    assert_eq!(kept.incoming().pinned(), Some(fingerprint.as_bytes()));
    assert_eq!(kept.outgoing().pinned(), Some(fingerprint.as_bytes()));
}

/// The card shows one fingerprint. The yes to it is none to the other server's certificate, which nobody has seen.
#[tokio::test]
async fn two_certificates_on_this_computer_are_two_questions() {
    let mut world = World::with(|imap, smtp| {
        imap.tls = Tls::First(Authority::new("One program").server(&["127.0.0.1"]));
        smtp.tls = Tls::Later(Authority::new("Another").server(&["127.0.0.1"]));
    })
    .await;
    by_hand(&mut world, ANN, servers("127.0.0.1")).await;
    let failure = world.failed().await;
    let of = |trouble: Option<crate::ServerTrouble>| match trouble.map(|one| one.problem) {
        Some(Problem::LocalProgram { fingerprint }) => Some(fingerprint),
        _ => None,
    };
    let (first, second) = (of(failure.incoming).unwrap(), of(failure.outgoing).unwrap());
    assert_ne!(first, second);
    world.press(AddingCommand::TrustProgram(first));
    let failure = world.failed().await;
    assert_eq!(
        (of(failure.incoming), of(failure.outgoing)),
        (None, Some(second))
    );
    assert_eq!(world.imap.sign_ins(), []);
    world.press(AddingCommand::TrustProgram(second));
    let (account, _) = world.added().await;
    let kept = world.bench.records.store.mail_servers(account.id).await;
    let kept = kept.unwrap().unwrap();
    assert_eq!(kept.incoming().pinned(), Some(first.as_bytes()));
    assert_eq!(kept.outgoing().pinned(), Some(second.as_bytes()));
}

#[tokio::test]
async fn a_certificate_is_not_asked_about_again_for_a_mistyped_password() {
    let own = Authority::new("A program here").server(&["127.0.0.1"]);
    let mut world = World::with(|imap, smtp| {
        imap.tls = Tls::First(own.clone());
        smtp.tls = Tls::Later(own);
    })
    .await;
    let mut mistyped = servers("127.0.0.1");
    mistyped.password = typed("not this");
    by_hand(&mut world, ANN, mistyped).await;
    let failure = world.failed().await;
    let Problem::LocalProgram { fingerprint } = failure.incoming.unwrap().problem else {
        panic!("not a program");
    };
    world.press(AddingCommand::TrustProgram(fingerprint));
    let failure = world.failed().await;
    assert_eq!(failure.incoming.unwrap().problem, Problem::WrongPassword);

    // The same servers with the right password: no question in between.
    world.press(AddingCommand::EnterServers);
    assert!(matches!(world.state().await, AddingState::ByHand { .. }));
    world.press(AddingCommand::UseServers(Box::new(servers("127.0.0.1"))));
    let (account, _) = world.added().await;
    let kept = world.bench.records.store.mail_servers(account.id).await;
    assert!(kept.unwrap().unwrap().incoming().pinned().is_some());
}

/// Checks the servers a person types.
pub(super) async fn by_hand(world: &mut World, address: &str, servers: TypedServers) {
    world.start(address);
    world.press(AddingCommand::EnterServers);
    assert_eq!(world.state().await, looking());
    assert!(matches!(world.state().await, AddingState::ByHand { .. }));
    world.press(AddingCommand::UseServers(Box::new(servers)));
}

/// One that is known by its address before anything is asked, at "münchen.example" as it is read and as it is sent.
#[tokio::test]
async fn an_account_that_is_here_is_named_however_its_domain_is_written() {
    let mut world = World::new().await;
    world.smtp.user = "ann";
    world.smtp.tls = world.imap.tls.clone();
    world.internet.mail(465, world.smtp.clone()).await;
    world.renew().await;
    let mut typed = servers("localhost");
    typed.outgoing_password = None;
    typed.outgoing = fields("localhost", "465", Encryption::Tls, "");
    world.start("ann@m\u{fc}nchen.example");
    world.press(AddingCommand::EnterServers);
    assert!(matches!(world.state().await, AddingState::Looking { .. }));
    assert!(matches!(world.state().await, AddingState::ByHand { .. }));
    world.press(AddingCommand::UseServers(Box::new(typed)));
    let (account, _) = world.added().await;
    let asked = world.internet.state().questions.len();
    for again in ["Ann@xn--mnchen-3ya.example", "ann@M\u{dc}NCHEN.example"] {
        world.start(again);
        let existing = account.clone();
        assert_eq!(world.state().await, AddingState::AlreadyAdded { existing });
        assert_eq!(world.internet.state().questions.len(), asked);
    }
    // One that only looks like it is another.
    world.start("ann@munchen.example");
    assert!(matches!(world.state().await, AddingState::Looking { .. }));
}

#[tokio::test]
async fn an_account_that_is_here_is_named() {
    let mut world = World::new().await;
    let mut one_password = servers("localhost");
    one_password.outgoing_password = None;
    world.smtp.user = "ann";
    world.smtp.tls = world.imap.tls.clone();
    world.internet.mail(465, world.smtp.clone()).await;
    world.renew().await;
    one_password.outgoing = fields("localhost", "465", Encryption::Tls, "");
    by_hand(&mut world, ANN, one_password).await;
    let (account, _) = world.added().await;
    // The same address: nobody is asked anything.
    let asked = world.internet.state().questions.len();
    world.start("Ann@Example.org");
    let already = AddingState::AlreadyAdded {
        existing: account.clone(),
    };
    assert_eq!(world.state().await, already);
    assert_eq!(world.internet.state().questions.len(), asked);
    // Another address of the same mailbox, with another server for outgoing mail: the passwords that work with the account's
    // own servers stay.
    let identity = world.bench.rows().await[0].identity.clone();
    by_hand(&mut world, "info@example.org", servers("localhost")).await;
    assert_eq!(world.checked().await, already);
    let kept = world.bench.vault.secret(&identity).unwrap();
    assert!(!kept.has_outgoing());
    // With the same servers they are taken over, as they have just worked.
    let mut same = servers("localhost");
    same.outgoing = fields("localhost", "465", Encryption::Tls, "ann");
    by_hand(&mut world, "info@example.org", same).await;
    assert_eq!(world.checked().await, AddingState::Saving);
    assert_eq!(world.bench.list().await.len(), 1);
    assert_eq!(world.state().await, already);
    assert_eq!(world.bench.rows().await.len(), 1);
    let kept = world.bench.vault.secret(&identity).unwrap();
    assert!(kept.has_outgoing());
}

#[tokio::test]
async fn an_account_in_its_undo_comes_back() {
    let mut world = World::new().await;
    let mut other_port = world.smtp.clone();
    other_port.tls = world.imap.tls.clone();
    world.internet.mail(465, other_port).await;
    world.renew().await;
    let mut servers = servers("localhost");
    by_hand(&mut world, ANN, servers.clone()).await;
    let (account, _) = world.added().await;
    for (is_changed, comes_back) in [(false, true), (true, false)] {
        world.bench.send(Command::RemoveAccount {
            account: account.id,
        });
        assert_eq!(world.bench.list().await.len(), 0);
        world.bench.count(0).await;
        assert!(matches!(world.bench.next().await, Event::AccountRemoved(_)));
        if is_changed {
            // The same mailbox, reached in another way: the account is made anew.
            servers.outgoing = fields("localhost", "465", Encryption::Tls, ANN);
        }
        by_hand(&mut world, ANN, servers.clone()).await;
        let (again, _) = world.added().await;
        assert_eq!(again.id == account.id, comes_back);
        assert_eq!(world.bench.rows().await.len(), 1);
        assert_eq!(world.bench.vault.secrets(), 1);
    }
}

#[tokio::test]
async fn offline_it_goes_on_by_itself_once() {
    let mut world = World::new().await;
    world.bench.network.send_replace(Connectivity::Offline);
    world.bench.quiet().await;
    world.start(ANN);
    assert_eq!(world.state().await, looking());
    let offline = |retries_when_online| AddingState::Offline {
        retries_when_online,
    };
    assert_eq!(world.state().await, offline(true));
    world.bench.network.send_replace(Connectivity::Online);
    assert_eq!(world.state().await, looking());
    assert!(matches!(world.state().await, AddingState::Password(_)));
    // While its answer is needed a second time, only the button does.
    world.press(AddingCommand::Cancel);
    assert_eq!(world.state().await, AddingState::Idle);
    world.bench.network.send_replace(Connectivity::Offline);
    world.bench.quiet().await;
    world.start(ANN);
    assert_eq!(world.state().await, looking());
    assert_eq!(world.state().await, offline(true));
    world.bench.network.send_replace(Connectivity::Unknown);
    assert_eq!(world.state().await, offline(false));
    world.press(AddingCommand::TryAgain);
    assert_eq!(world.state().await, looking());
    assert!(matches!(world.state().await, AddingState::Password(_)));
}

#[tokio::test]
async fn a_given_up_account_says_nothing_more() {
    let mut world = World::new().await;
    world.internet.page(FILE, Page::Silent);
    world.start(ANN);
    assert_eq!(world.state().await, looking());
    world.press(AddingCommand::Cancel);
    assert_eq!(world.state().await, AddingState::Idle);
    world.press(AddingCommand::TryAgain);
    world.press(AddingCommand::Continue);
    world.bench.quiet().await;
    // A sign-in in the browser ends it too, and says so with its own states.
    world.start(ANN);
    assert_eq!(world.state().await, looking());
    world.bench.add(&Person::work(1)).await;
    world.bench.quiet().await;
}

#[tokio::test]
async fn an_answer_that_was_on_its_way_doesnt_close_the_fields() {
    let mut world = World::new().await;
    world.internet.page(FILE, Page::Silent);
    world.start(ANN);
    assert_eq!(world.state().await, looking());
    world.press(AddingCommand::EnterServers);
    // The lookup had its answer when the button was pressed. It is the manager's first task.
    for generation in 0..=2 {
        let step = Step::Looked(Ok(Outcome::Microsoft));
        let answer = Input::Adding { generation, step };
        world.bench.inputs.send(answer).unwrap();
    }
    assert!(matches!(world.state().await, AddingState::ByHand { .. }));
    world.bench.quiet().await;
}

#[tokio::test]
async fn a_locked_keyring_holds_the_password_until_it_is_open() {
    let mut world = World::new().await;
    world.find().await;
    world.bench.vault.set_door(Door::Locked);
    world.type_password(PASSWORD);
    assert_eq!(world.checked().await, AddingState::Saving);
    assert_eq!(world.state().await, AddingState::KeyringLocked);
    world.nothing_was_kept().await;
    // The button of the browser's card is another one.
    world.bench.send(Command::ContinueSignIn);
    world.bench.quiet().await;
    world.bench.vault.set_door(Door::Open);
    world.press(AddingCommand::Continue);
    world.added().await;
    assert_eq!(world.bench.vault.secrets(), 1);
    // The servers were asked once.
    assert_eq!(world.imap.sign_ins().len(), 1);
}

#[tokio::test]
async fn what_cannot_be_saved_leaves_nothing() {
    enum Fault {
        NoKeyring,
        Keyring,
        Database,
    }
    for fault in [Fault::NoKeyring, Fault::Keyring, Fault::Database] {
        let mut world = World::new().await;
        world.find().await;
        match fault {
            Fault::NoKeyring => world.bench.vault.fail(Op::Save, unavailable()),
            Fault::Keyring => world.bench.vault.fail(Op::Save, failed()),
            Fault::Database => world
                .bench
                .records
                .fail(Call::AddPending, StoreError::Closed),
        }
        world.type_password(PASSWORD);
        assert_eq!(world.checked().await, AddingState::Saving);
        assert_eq!(world.bench.list().await.len(), 0);
        let state = world.state().await;
        match fault {
            Fault::NoKeyring => assert_eq!(state, AddingState::NoKeyring),
            Fault::Keyring => assert!(matches!(
                state,
                AddingState::Local {
                    problem: LocalProblem::Keyring,
                    ..
                }
            )),
            Fault::Database => assert!(matches!(
                state,
                AddingState::Local {
                    problem: LocalProblem::Storage,
                    ..
                }
            )),
        }
        world.nothing_was_kept().await;
    }
}

#[tokio::test]
async fn nothing_of_a_person_is_printed() {
    let mut world = World::new().await;
    world.start(ANN);
    world.press(AddingCommand::EnterServers);
    let mut printed = format!(
        "{:?}",
        Command::Adding(AddingCommand::SignIn {
            servers: MailServerNames {
                incoming: ServerName::of_host(&Host::new(HOST).unwrap()),
                outgoing: ServerName::of_host(&Host::new(HOST).unwrap()),
            },
            password: typed(PASSWORD),
        })
    );
    write!(printed, "{:?}{:?}", servers(HOST), world.state().await).unwrap();
    write!(printed, "{:?}", world.state().await).unwrap();
    world.press(AddingCommand::UseServers(Box::new(TypedServers {
        password: typed("wrong"),
        ..servers("localhost")
    })));
    let failure = world.failed().await;
    write!(printed, "{failure:?}").unwrap();
    for private in ["ann", "example", PASSWORD, "wrong"] {
        assert!(!printed.contains(private), "{private} in {printed}");
    }
}

/// The program has another certificate between the question and the answer.
#[tokio::test]
async fn a_certificate_changes_between_the_question_and_the_answer() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let old = Authority::new("One program").server(&["127.0.0.1"]);
    let mut world = World::with(|imap, smtp| {
        imap.tls = Tls::First(old.clone());
        smtp.tls = Tls::Later(old);
    })
    .await;
    let before = world.imap.clone();
    let mut after = world.imap.clone();
    after.tls = Tls::First(Authority::new("Somebody else").server(&["127.0.0.1"]));
    let has_changed = Arc::new(AtomicBool::new(false));
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    world.internet.ports.insert(993, port);
    let (flag, one, other) = (Arc::clone(&has_changed), before.clone(), after.clone());
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let server = if flag.load(Ordering::SeqCst) {
                &other
            } else {
                &one
            };
            tokio::spawn(server.clone().serve(stream));
        }
    });
    world.renew().await;
    by_hand(&mut world, ANN, servers("127.0.0.1")).await;
    let Problem::LocalProgram { fingerprint: shown } =
        world.failed().await.incoming.unwrap().problem
    else {
        panic!("not a program");
    };
    has_changed.store(true, Ordering::SeqCst);
    world.press(AddingCommand::TrustProgram(shown));
    let failure = world.failed().await;
    assert!(failure.outgoing.is_none());
    let Problem::CertificateChanged { fingerprint: new } = failure.incoming.unwrap().problem else {
        panic!("the other certificate was taken");
    };
    assert_ne!(new, shown);
    assert!(before.sign_ins().is_empty() && after.sign_ins().is_empty());
    // The old yes once more counts for nothing.
    world.press(AddingCommand::TrustProgram(shown));
    world.press(AddingCommand::TrustProgram(new));
    let (account, _) = world.added().await;
    let kept = world.bench.records.store.mail_servers(account.id).await;
    let kept = kept.unwrap().unwrap();
    assert_eq!(kept.incoming().pinned(), Some(new.as_bytes()));
    assert_eq!(kept.outgoing().pinned(), Some(shown.as_bytes()));
}
