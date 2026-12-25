use std::path::PathBuf;
use std::time::Duration;

use my_mail_core::{
    AccountKind, AddressProblem, CheckStep, CheckSteps, ClientProblem, ConfirmServers,
    GoogleProblem, LocalProblem, Losses, PasswordCard, ServerFields, ServerName,
};

use my_mail_net::{Fingerprint, Host};

use super::*;
use crate::bridge::mail_data::tests::account;

fn window() -> ParentWindow {
    ParentWindow::none()
}

fn clock(_: Timestamp) -> String {
    "10:15".to_owned()
}

fn told(view: &mut AddingView, state: &AddingState) -> Vec<Effect> {
    view.told(state, &clock)
}

fn press(view: &mut AddingView, action: &str) -> Vec<Effect> {
    press_when(view, action, Press::after_reading())
}

fn press_when(view: &mut AddingView, action: &str, press: Press) -> Vec<Effect> {
    view.press(
        action,
        TypedPassword::new("secret".to_owned()),
        window(),
        press,
    )
}

/// What went to the core's adding flow.
fn sent(effects: &[Effect]) -> Vec<&AddingCommand> {
    let commands = effects.iter().filter_map(|effect| match effect {
        Effect::Send(Command::Adding(command)) => Some(command),
        _ => None,
    });
    commands.collect()
}

fn started(address: &str) -> AddingView {
    let mut view = AddingView::default();
    view.start(address, window());
    view
}

fn server(before: &str, domain: &str) -> ServerName {
    ServerName {
        before: before.to_owned(),
        domain: domain.to_owned(),
    }
}

fn names(domain: &str) -> MailServerNames {
    MailServerNames {
        incoming: server("imap.", domain),
        outgoing: server("smtp.", domain),
    }
}

/// The card for the password, for servers of this domain.
fn password_at(domain: &str) -> AddingState {
    let AddingState::Password(card) = password() else {
        unreachable!("it is one");
    };
    AddingState::Password(PasswordCard {
        servers: names(domain),
        ..card
    })
}

fn club() -> AccountSummary {
    AccountSummary {
        server: Some("mail.example.org".to_owned()),
        display_name: "Club".to_owned(),
        needs_sign_in: true,
        ..account(AccountKind::MailServer, "club@example.org")
    }
}

fn password() -> AddingState {
    AddingState::Password(PasswordCard {
        address: "club@example.org".to_owned(),
        renews: None,
        place: "example.net".to_owned(),
        servers: names("example.net"),
        help: None,
        turn_on: None,
        confirm: None,
    })
}

fn fields() -> ServerFields {
    ServerFields {
        host: "mail.example.org".to_owned(),
        port: "993".to_owned(),
        encryption: my_mail_core::Encryption::Tls,
        user: "club".to_owned(),
    }
}

fn by_hand() -> AddingState {
    AddingState::ByHand {
        incoming: fields(),
        outgoing: ServerFields {
            port: "465".to_owned(),
            ..fields()
        },
        changes: None,
        outgoing_is_own: false,
        is_inside_network: false,
    }
}

fn checking(steps: CheckSteps) -> AddingState {
    AddingState::Checking {
        place: "example.net".to_owned(),
        steps,
    }
}

fn trouble(problem: ServerProblem) -> ServerTrouble {
    ServerTrouble {
        server: server("imap.", "example.net"),
        port: 993,
        problem,
        details: "the details".to_owned(),
    }
}

fn failed(problem: ServerProblem) -> AddingState {
    AddingState::Failed(Box::new(CheckFailure {
        servers: names("example.net"),
        incoming: Some(trouble(problem)),
        outgoing: None,
        can_read: false,
        keeps_password: true,
    }))
}

fn actions(view: &AddingView) -> Vec<&'static str> {
    view.card()
        .buttons
        .iter()
        .map(|(action, _)| *action)
        .collect()
}

/// A view at a card that followed the password field.
fn after(state: &AddingState) -> AddingView {
    let mut view = started("club@example.org");
    told(&mut view, &password());
    told(&mut view, &checking(CheckSteps::default()));
    told(&mut view, state);
    view
}

#[test]
fn the_first_card_names_the_kind_that_was_pressed() {
    let mut view = AddingView::default();
    assert_eq!(view.address_label(), "Your email address");
    assert!(!view.can_go_back());
    assert_eq!(view.choose_kind("yahoo", " ", window()), []);
    assert_eq!(view.address_label(), "Your Yahoo address");
    assert_eq!(view.choose_kind("other", "", window()), []);
    assert_eq!(view.address_label(), "Your email address");
    assert_eq!(view.choose_kind("nothing", "", window()), []);
    let effects = view.choose_kind("icloud", "sam@icloud.com", window());
    assert!(matches!(sent(&effects)[..], [AddingCommand::Start { .. }]));
    assert_eq!(view.open(), []);
    assert_eq!(view.address_label(), "Your email address");
    assert_eq!(view.address(), "");
}

#[test]
fn microsoft_needs_no_address_and_goes_on_in_the_other_object() {
    let mut view = AddingView::default();
    let effects = view.choose_kind("microsoft", "", window());
    assert!(matches!(effects[0], Effect::Started(_, Start::Ours)));
    assert!(matches!(
        effects[1],
        Effect::Send(Command::StartSignIn { .. })
    ));
    assert_eq!(view.card().state, "microsoft");
    // Its own "Cancel" brings the first card back.
    view.sign_in_told(&SignInState::Idle);
    assert_eq!(view.card().state, "address");
    // From an address, with "Back" here.
    let mut view = started("alex@example.com");
    told(
        &mut view,
        &AddingState::Microsoft {
            domain: "example.com".to_owned(),
        },
    );
    assert_eq!(view.card().state, "microsoft");
    assert_eq!(view.back(), [Effect::CancelSignIn]);
    assert_eq!(view.address(), "alex@example.com");
}

/// The core speaks of it by the number that was remembered.
#[test]
fn a_sign_in_is_remembered_with_the_number_it_is_sent_with() {
    let mut view = AddingView::default();
    let mut numbers = Vec::new();
    for effects in [
        view.choose_kind("microsoft", "", window()),
        view.start("alex@example.com", window()),
        view.renew(&club(), window()),
    ] {
        let Effect::Started(remembered, _) = effects[0] else {
            panic!("{effects:?}");
        };
        let sent = match &effects[1] {
            Effect::Send(
                Command::StartSignIn { attempt, .. }
                | Command::SignInAgain { attempt, .. }
                | Command::Adding(AddingCommand::Start { attempt, .. }),
            ) => *attempt,
            other => panic!("{other:?}"),
        };
        assert_eq!(remembered, sent);
        assert!(!numbers.contains(&sent), "a new one each time");
        numbers.push(sent);
    }
}

#[test]
fn an_address_that_cannot_be_one_is_said_under_its_field() {
    let mut view = started("alex@example");
    let effects = told(
        &mut view,
        &AddingState::BadAddress(AddressProblem::NoEnding),
    );
    assert_eq!(view.card().state, "address");
    assert_eq!(view.card().wrong_field, "address");
    assert!(view.address_problem().starts_with("The end is missing"));
    assert_eq!(
        effects,
        [Effect::Announce(view.address_problem().to_owned())]
    );
    view.start("alex@example.com", window());
    assert_eq!(view.address_problem(), "");
}

#[test]
fn another_server_opens_the_fields_as_soon_as_it_can() {
    let mut view = AddingView::default();
    view.choose_kind("other", "club@example.org", window());
    let looking = AddingState::Looking {
        domain: "example.org".to_owned(),
    };
    let effects = told(&mut view, &looking);
    assert_eq!(sent(&effects), [&AddingCommand::EnterServers]);
    // Only once: afterwards the user goes where he wants.
    assert_eq!(sent(&told(&mut view, &looking)), [] as [&AddingCommand; 0]);
}

#[test]
fn what_was_said_of_a_card_that_was_left_is_not_heard() {
    let mut view = started("club@example.org");
    told(&mut view, &password());
    assert_eq!(sent(&view.back()), [&AddingCommand::Cancel]);
    assert_eq!(view.card().state, "address");
    assert_eq!(told(&mut view, &checking(CheckSteps::default())), []);
    // Started again before the core said that the first was over.
    view.start("sam@example.org", window());
    assert_eq!(told(&mut view, &failed(ServerProblem::Busy)), []);
    assert_eq!(told(&mut view, &AddingState::Idle), []);
    told(&mut view, &password());
    assert_eq!(view.card().state, "password");
}

#[test]
fn cancel_closes_the_dialog() {
    let mut view = started("club@example.org");
    told(&mut view, &password());
    let effects = press(&mut view, action::CANCEL);
    assert_eq!(sent(&effects), [&AddingCommand::Cancel]);
    assert_eq!(effects.last(), Some(&Effect::Finished(None)));
}

#[test]
fn gmail_offers_two_ways() {
    let mut view = started("sam@gmail.com");
    told(&mut view, &AddingState::HowGmail);
    assert_eq!(view.card().choices.len(), 2);
    assert_eq!(view.choice(), 0);
    assert_eq!(
        sent(&press(&mut view, action::CONTINUE)),
        [&AddingCommand::UseAppPassword]
    );
    view.choose(1);
    view.choose(7);
    assert_eq!(view.choice(), 1);
    assert_eq!(
        sent(&press(&mut view, action::CONTINUE)),
        [&AddingCommand::UseOwnClient]
    );
}

fn own_client(problem: Option<ClientProblem>) -> AddingState {
    AddingState::OwnClient {
        address: "sam@gmail.com".to_owned(),
        account: None,
        problem,
    }
}

#[test]
fn a_google_client_comes_from_a_file_or_from_the_clipboard() {
    let mut view = started("sam@gmail.com");
    told(&mut view, &own_client(None));
    assert_eq!(view.card().steps.len(), 5);
    assert!(
        matches!(&view.open_step(0)[..], [Effect::Open(page)] if page.starts_with("https://console.cloud.google.com/"))
    );
    assert!(view.open_step(1).is_empty() && view.open_step(9).is_empty());
    let effects = press(&mut view, action::CHOOSE_FILE);
    let [
        Effect::Send(Command::ChooseFile {
            request,
            choice: FileChoice::GoogleClient,
            ..
        }),
    ] = effects[..]
    else {
        panic!("a file chooser, not {effects:?}");
    };
    // One chooser at a time.
    assert_eq!(press(&mut view, action::CHOOSE_FILE), [] as [Effect; 0]);
    let file = PathBuf::from("/home/sam/client.json");
    let chosen = Chosen::Files(vec![file.clone()]);
    assert_eq!(view.file_chosen(request + 1, &chosen), [] as [Effect; 0]);
    let effects = view.file_chosen(request, &chosen);
    assert_eq!(
        sent(&effects),
        [&AddingCommand::ReadClientFile(file.clone())]
    );
    told(&mut view, &own_client(Some(ClientProblem::WebApplication)));
    assert_eq!(view.card().state, "wrong-file");
    let dropped = view.use_file(file);
    assert_eq!(sent(&dropped).len(), 1);
    assert_eq!(press(&mut view, action::PASTE), [] as [Effect; 0]);
    assert_eq!(view.card().state, "paste-client");
    let effects = view.use_client(" id ", TypedPassword::new("s".to_owned()));
    assert!(matches!(sent(&effects)[..], [AddingCommand::PasteClient { id, .. }] if id == "id"));
    told(&mut view, &own_client(Some(ClientProblem::Secret)));
    assert_eq!(view.card().state, "paste-client");
    assert_eq!(view.card().wrong_field, "client-secret");
    assert_eq!(view.back(), [] as [Effect; 0]);
    assert_eq!(view.card().state, "own-client");
    // An app password is still offered: the account is a new one.
    assert!(
        view.card()
            .links
            .iter()
            .any(|(link, _)| *link == action::APP_PASSWORD)
    );
}

#[test]
fn a_new_password_right_after_a_cancelled_card_is_not_closed_by_its_answer() {
    let mut view = started("sam@example.org");
    told(&mut view, &password());
    press(&mut view, action::CANCEL);
    view.renew(&club(), window());
    assert_eq!(told(&mut view, &AddingState::Idle), []);
    assert_eq!(view.card().state, "opening");
    told(&mut view, &password());
    assert_eq!(view.card().state, "password");
}

#[test]
fn how_to_get_an_app_password_is_no_reproach() {
    let mut view = after(&failed(ServerProblem::AppPasswordNeeded));
    assert_eq!(view.card().field_label, "");
    assert_eq!(
        sent(&press(&mut view, action::HOW)),
        [&AddingCommand::TryAgain]
    );
    told(&mut view, &password());
    assert_eq!(view.card().field_problem, "");
    // Asked for by "Try again" it says what was wrong.
    let mut view = after(&failed(ServerProblem::MailAppsOff { is_certain: false }));
    press(&mut view, action::TRY_AGAIN);
    told(&mut view, &password());
    assert_eq!(view.card().field_problem, "Not accepted for this user name");
}

#[test]
fn a_file_chooser_that_fails_says_so() {
    let mut view = started("sam@gmail.com");
    told(&mut view, &own_client(None));
    for (chosen, count) in [(Chosen::Cancelled, 0), (Chosen::Failed, 1)] {
        press(&mut view, action::CHOOSE_FILE);
        let request = view.choosing.expect("a chooser is open");
        assert_eq!(view.file_chosen(request, &chosen).len(), count);
        assert_eq!(view.choosing, None);
    }
}

#[test]
fn googles_problems_have_their_cards() {
    let problems = [
        (GoogleProblem::Declined, "declined"),
        (GoogleProblem::MailNotAllowed, "mail-not-allowed"),
        (
            GoogleProblem::GmailOff {
                page: "https://console.cloud.google.com/x".to_owned(),
            },
            "gmail-off",
        ),
        (
            GoogleProblem::ClientRefused {
                details: "org_internal".to_owned(),
            },
            "client-refused",
        ),
        (
            GoogleProblem::NeedsAdmin {
                client_id: "1.apps.googleusercontent.com".to_owned(),
            },
            "needs-admin",
        ),
        (
            GoogleProblem::WrongAccount {
                expected: account(AccountKind::Gmail, "sam@gmail.com"),
            },
            "wrong-account",
        ),
        (GoogleProblem::NotYet, "not-yet"),
        (GoogleProblem::NotYetAt(at_dav()), "not-yet"),
        (
            GoogleProblem::Other {
                details: "500".to_owned(),
            },
            "failed",
        ),
    ];
    for (problem, state) in problems {
        let mut view = started("sam@gmail.com");
        told(&mut view, &AddingState::Google(problem));
        assert_eq!(view.card().state, state);
        assert!(!view.card().buttons.is_empty() && !view.card().title.is_empty());
    }
    // Another way in is offered to a new account.
    let mut view = started("sam@gmail.com");
    told(&mut view, &AddingState::Google(GoogleProblem::Declined));
    let words: Vec<&str> = view.card().links.iter().map(|link| &*link.1).collect();
    assert_eq!(words, ["Use an app password instead"]);
    let mut view = started("sam@gmail.com");
    told(
        &mut view,
        &AddingState::Google(GoogleProblem::GmailOff {
            page: "https://console.cloud.google.com/x".to_owned(),
        }),
    );
    assert_eq!(
        press(&mut view, action::OPEN_PAGE),
        [Effect::Open(
            "https://console.cloud.google.com/x".to_owned()
        )]
    );
}

#[test]
fn a_refused_password_is_typed_again_on_the_same_card() {
    let mut view = after(&failed(ServerProblem::WrongPassword));
    assert_eq!(view.card().state, "wrong-password");
    assert_eq!(view.card().title, "example.net didn't accept the password");
    assert_eq!(view.card().field_problem, "Not accepted for this user name");
    assert_eq!(view.card().details, "the details");
    // Nothing typed: nothing is sent.
    let empty = TypedPassword::new(String::new());
    let effects = view.press(action::SIGN_IN_AGAIN, empty, window(), Press::at_once());
    assert_eq!(effects, [] as [Effect; 0]);
    let effects = press(&mut view, action::SIGN_IN_AGAIN);
    assert!(matches!(
        sent(&effects)[..],
        [AddingCommand::TryAgain, AddingCommand::SignIn { .. }]
    ));
    // The core goes by the field; the card stays until the check begins.
    told(&mut view, &password());
    assert_eq!(view.card().state, "wrong-password");
    told(&mut view, &checking(CheckSteps::default()));
    assert_eq!(view.card().state, "checking");
}

#[test]
fn a_password_is_for_the_servers_of_its_card() {
    let to = |effects: &[Effect]| {
        sent(effects).into_iter().find_map(|command| match command {
            AddingCommand::SignIn { servers, .. } => Some(servers.clone()),
            _ => None,
        })
    };
    let mut view = started("club@example.org");
    told(&mut view, &password_at("example.com"));
    let effects = press(&mut view, action::SIGN_IN);
    assert_eq!(to(&effects), Some(names("example.com")));

    // Typed again under the refusal, but by then it is about other servers: that card is shown.
    let mut view = after(&failed(ServerProblem::WrongPassword));
    let effects = press(&mut view, action::SIGN_IN_AGAIN);
    assert_eq!(to(&effects), Some(names("example.net")));
    told(&mut view, &password_at("example.com"));
    assert_eq!(view.card().state, "password");
    let effects = press(&mut view, action::SIGN_IN);
    assert_eq!(to(&effects), Some(names("example.com")));
}

#[test]
fn a_yes_names_what_the_card_showed() {
    let name = Host::new("host7.example.net").unwrap();
    let mut view = after(&failed(ServerProblem::OtherName {
        offer: Some(name.clone()),
        names: vec![name.as_str().to_owned()],
    }));
    let effects = press(&mut view, action::USE_NAME);
    assert_eq!(sent(&effects), [&AddingCommand::UseOfferedName(name)]);
    let fingerprint = Fingerprint::of(b"a program");
    for problem in [
        ServerProblem::LocalProgram { fingerprint },
        ServerProblem::CertificateChanged { fingerprint },
    ] {
        let mut view = after(&failed(problem));
        assert_eq!(view.card().copy_text, fingerprint.to_string());
        let effects = press(&mut view, action::TRUST);
        assert_eq!(sent(&effects), [&AddingCommand::TrustProgram(fingerprint)]);
    }
}

#[test]
fn a_password_from_the_form_is_changed_in_the_form() {
    let mut view = started("club@example.org");
    told(&mut view, &by_hand());
    told(&mut view, &checking(CheckSteps::default()));
    told(&mut view, &failed(ServerProblem::WrongPassword));
    assert_eq!(view.card().field_label, "");
    assert_eq!(
        sent(&press(&mut view, action::TRY_AGAIN)),
        [&AddingCommand::TryAgain]
    );
    told(&mut view, &by_hand());
    let form = &view.card().form;
    assert_eq!(
        form.incoming.password_problem,
        "Not accepted for this user name"
    );
    assert_eq!(view.card().wrong_field, "incoming.password");
}

#[test]
fn an_outgoing_password_of_its_own() {
    let mut view = started("club@example.org");
    told(&mut view, &by_hand());
    told(&mut view, &checking(CheckSteps::default()));
    let failure = CheckFailure {
        servers: names("example.net"),
        incoming: None,
        outgoing: Some(ServerTrouble {
            server: server("smtp.", "example.net"),
            ..trouble(ServerProblem::WrongPassword)
        }),
        can_read: true,
        keeps_password: true,
    };
    told(&mut view, &AddingState::Failed(Box::new(failure)));
    assert_eq!(
        view.card().text,
        "example.net lets you read but not send: smtp.example.net didn't accept the password."
    );
    assert_eq!(actions(&view), [action::ENTER_SERVERS, action::CANCEL]);
    told(&mut view, &by_hand());
    assert!(!view.card().form.same);
    assert_eq!(view.card().wrong_field, "outgoing.password");
}

#[test]
fn another_port_that_answers_is_said_under_the_port() {
    let problem = || ServerProblem::NoAnswer {
        other: Some(my_mail_core::Way {
            port: 143,
            encryption: my_mail_core::Encryption::StartTls,
        }),
    };
    let mut view = started("club@example.org");
    told(&mut view, &by_hand());
    told(&mut view, &checking(CheckSteps::default()));
    let effects = told(&mut view, &failed(problem()));
    assert_eq!(sent(&effects), [&AddingCommand::EnterServers]);
    assert_eq!(view.card().state, "checking");
    told(&mut view, &by_hand());
    let form = &view.card().form;
    assert_eq!(
        form.incoming.port_problem,
        "Nothing answers there. Port 143 does."
    );
    // The user changes it himself.
    assert_eq!(form.incoming.port, "993");
    assert_eq!(view.card().wrong_field, "incoming.port");
    // Found by my-mail itself, not typed: the card says it.
    assert_eq!(after(&failed(problem())).card().state, "no-answer");
}

#[test]
fn every_trouble_with_a_server_has_its_card() {
    let problems = [
        (ServerProblem::WrongPassword, "wrong-password"),
        (ServerProblem::AppPasswordNeeded, "app-password-needed"),
        (
            ServerProblem::MailAppsOff { is_certain: false },
            "mail-apps-off",
        ),
        (ServerProblem::PlanWithoutMailApps, "no-mail-apps"),
        (
            ServerProblem::TooManyTries {
                wait: Duration::from_mins(5),
            },
            "too-many-tries",
        ),
        (ServerProblem::NoEncryption { other: None }, "no-encryption"),
        (ServerProblem::NoSuchServer, "no-such-server"),
        (ServerProblem::NoAnswer { other: None }, "no-answer"),
        (
            ServerProblem::NotAMailServer { other: None },
            "not-a-mail-server",
        ),
        (ServerProblem::CertificateDate, "certificate"),
        (ServerProblem::Tampered, "tampered"),
        (ServerProblem::NoSignInMethod, "no-way-to-sign-in"),
        (ServerProblem::Busy, "busy-server"),
        (ServerProblem::ConnectionLost, "connection-lost"),
        (ServerProblem::Refused, "refused"),
        (ServerProblem::PrivateServer, "inside-network"),
    ];
    for (problem, state) in problems {
        let view = after(&failed(problem));
        assert_eq!(view.card().state, state);
        assert!(!view.card().buttons.is_empty(), "{state}");
        assert!(
            !view.card().title.is_empty() && !view.card().text.is_empty(),
            "{state}"
        );
    }
    let view = after(&failed(ServerProblem::TooManyTries {
        wait: Duration::from_mins(5),
    }));
    assert_eq!(
        view.card().text,
        "example.net asks to wait. Try again at 10:15."
    );
}

#[test]
fn an_outgoing_server_inside_the_network_says_that_mail_can_be_read() {
    let failure = CheckFailure {
        servers: names("example.net"),
        incoming: None,
        outgoing: Some(trouble(ServerProblem::PrivateServer)),
        can_read: true,
        keeps_password: true,
    };
    let view = after(&AddingState::Failed(Box::new(failure)));
    assert_eq!(view.card().state, "outgoing-inside-network");
    assert_eq!(view.card().lines[0].word, "checked");
    assert_eq!(view.card().note, "Your password went to neither server.");
}

#[test]
fn a_line_of_the_check_that_is_done_is_read_aloud() {
    let mut view = started("club@example.org");
    told(&mut view, &password());
    let mut steps = CheckSteps {
        encrypted: CheckStep::Running,
        ..CheckSteps::default()
    };
    told(&mut view, &checking(steps));
    steps.encrypted = CheckStep::Done;
    steps.incoming = CheckStep::Running;
    let effects = told(&mut view, &checking(steps));
    assert_eq!(
        effects,
        [Effect::Announce(
            "Encrypted connection, encrypted".to_owned()
        )]
    );
    let words: Vec<_> = view.card().lines.iter().map(|line| &*line.word).collect();
    assert_eq!(words, ["encrypted", "signing in…", "", ""]);
}

#[test]
fn fields_that_cannot_be_right_are_marked() {
    let mut view = started("club@example.org");
    told(&mut view, &by_hand());
    let outgoing = FieldProblems {
        port: true,
        user: true,
        ..FieldProblems::default()
    };
    told(
        &mut view,
        &AddingState::BadServers {
            incoming: FieldProblems::default(),
            outgoing,
        },
    );
    let form = &view.card().form;
    assert_eq!(
        form.outgoing.port_problem,
        "A port is a number up to 65535."
    );
    assert_eq!(form.incoming.port_problem, "");
    assert_eq!(view.card().wrong_field, "outgoing.port");
}

#[test]
fn typed_servers_go_only_from_the_form() {
    let typed = || TypedServers {
        incoming: fields(),
        password: TypedPassword::new("secret".to_owned()),
        outgoing: fields(),
        outgoing_password: None,
    };
    let mut view = started("club@example.org");
    assert_eq!(view.use_servers(typed()), [] as [Effect; 0]);
    told(&mut view, &by_hand());
    let effects = view.use_servers(typed());
    assert!(matches!(sent(&effects)[..], [AddingCommand::UseServers(_)]));
    // A button that belongs to another card does nothing.
    assert_eq!(press(&mut view, action::TRUST), [] as [Effect; 0]);
}

fn left(calendar: bool) -> LeftOut {
    LeftOut {
        calendar,
        ..LeftOut::default()
    }
}

#[test]
fn an_added_account_ends_the_card_unless_google_left_something_out() {
    let mut view = started("club@example.org");
    let new = club();
    let added = |asks_folders, left_out| AddingState::Added {
        account: new.clone(),
        asks_folders,
        left_out,
    };
    let effects = told(&mut view, &added(true, left(false)));
    assert_eq!(effects[0], Effect::AskFolders(new.id));
    assert_eq!(effects[1], Effect::Finished(Some(new.id)));
    assert_eq!(view.card().state, "added");
    assert!(
        view.card()
            .text
            .starts_with("Signed in as Club <club@example.org>.")
    );
    told(&mut view, &AddingState::Idle);
    assert_eq!(view.card().state, "added");
    // Adding the next one begins without a word to the core.
    assert_eq!(view.open(), []);

    let mut view = started("sam@gmail.com");
    let effects = told(&mut view, &added(false, left(true)));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Finished(_)))
    );
    assert_eq!(view.card().state, "left-out");
    assert_eq!(
        view.card().text,
        "Your mail works. The calendar was left unticked, so it stays empty here."
    );
    assert!(matches!(
        sent(&press(&mut view, action::ASK_GOOGLE_AGAIN))[..],
        [AddingCommand::AskGoogleAgain { account, .. }] if *account == new.id
    ));
    assert_eq!(
        press(&mut view, action::GO_TO_ACCOUNT),
        [Effect::Finished(Some(new.id))]
    );
}

#[test]
fn an_account_that_is_here_already() {
    let mut view = started("club@example.org");
    let existing = club();
    told(
        &mut view,
        &AddingState::AlreadyAdded {
            existing: existing.clone(),
        },
    );
    let shown = view.card().account.clone().expect("the account in a box");
    assert_eq!(shown.name, "Club");
    let mut other = view.clone();
    let effects = press(&mut view, action::GO_TO_ACCOUNT);
    assert_eq!(effects.last(), Some(&Effect::Finished(Some(existing.id))));
    press(&mut other, action::ANOTHER);
    assert_eq!((other.card().state, other.address()), ("address", ""));
}

#[test]
fn a_new_password_begins_again_where_the_core_has_nothing_left() {
    let account = club();
    let mut view = AddingView::default();
    let effects = view.renew(&account, window());
    assert!(matches!(&effects[0], Effect::Started(_, Start::Again(of)) if *of == account));
    assert!(matches!(
        effects[1],
        Effect::Send(Command::SignInAgain { .. })
    ));
    assert_eq!(view.card().state, "opening");
    let card = PasswordCard {
        address: account.address.clone(),
        renews: Some(account.clone()),
        place: "example.net".to_owned(),
        servers: names("example.net"),
        help: None,
        turn_on: None,
        confirm: None,
    };
    told(&mut view, &AddingState::Password(card));
    assert_eq!(
        view.card().title,
        "Your example.net account needs a new password"
    );
    assert_eq!(
        view.card().text,
        "example.net no longer accepts the one my-mail has."
    );
    told(&mut view, &AddingState::NoKeyring);
    let effects = press(&mut view, action::RESTART);
    assert!(matches!(
        effects.last(),
        Some(Effect::Send(Command::SignInAgain { account: id, .. })) if *id == account.id
    ));
    told(&mut view, &AddingState::AccountGone);
    assert!(
        view.card()
            .text
            .starts_with("Club was removed from my-mail")
    );
    let effects = press(&mut view, action::ADD_AGAIN);
    assert!(
        matches!(sent(&effects)[..], [AddingCommand::Start { address, .. }] if address == "club@example.org")
    );
}

#[test]
fn an_account_with_an_app_password_goes_through_the_five_steps() {
    let account = AccountSummary {
        server: Some("imap.gmail.com".to_owned()),
        ..club()
    };
    let mut view = AddingView::default();
    let set_up = AddingCommand::SetUpOwnClient {
        account: account.id,
        agreed: leaving(Some("dav.example.org"), None),
    };
    let effects = view.set_up_own_client(&account, leaving(Some("dav.example.org"), None));
    assert_eq!(sent(&effects), [&set_up]);
    assert_eq!(view.card().state, "opening");
    let steps = AddingState::OwnClient {
        address: account.address.clone(),
        account: Some(account.clone()),
        problem: None,
    };
    told(&mut view, &steps);
    assert_eq!(view.card().state, "own-client");
    // It has one already.
    let links: Vec<&str> = view.card().links.iter().map(|link| link.0).collect();
    assert_eq!(links, [action::PASTE]);
    let ready = AddingState::ClientReady {
        client_id: "1.apps.googleusercontent.com".to_owned(),
        account: None,
    };
    told(&mut view, &ready);
    assert_eq!(view.card().title, "Your Google client is ready");
    told(&mut view, &AddingState::LookingAtGmail);
    assert_eq!(view.card().title, "", "no account is added");
    assert_eq!(actions(&view), [action::CANCEL]);
    told(&mut view, &AddingState::Google(GoogleProblem::NotYet));
    let again = press(&mut view, action::TRY_AGAIN);
    assert_eq!(sent(&again), [&AddingCommand::TryAgain]);
    let waits = view.card().clone();
    told(
        &mut view,
        &AddingState::Google(GoogleProblem::NotYetAt(at_dav())),
    );
    let at_server = view.card();
    assert_eq!(
        at_server.text,
        "A change to your calendar or contacts hasn't reached dav.example.org yet. my-mail changes nothing until that is done."
    );
    assert_eq!(
        (&at_server.title, &at_server.note, &at_server.buttons),
        (&waits.title, &waits.note, &waits.buttons)
    );
    told(&mut view, &AddingState::NoKeyring);
    let again = press(&mut view, action::RESTART);
    assert_eq!(sent(&again), [&set_up]);
    let effects = told(
        &mut view,
        &AddingState::Renewed {
            account: account.clone(),
            left_out: LeftOut::default(),
        },
    );
    assert!(effects.contains(&Effect::Finished(Some(account.id))));
}

fn at_dav() -> ServerName {
    server("dav.", "example.org")
}

fn leaving(calendars: Option<&str>, contacts: Option<&str>) -> Leaving {
    let name = |host: &str| {
        let (before, domain) = host.split_once('.').unwrap();
        server(&format!("{before}."), domain)
    };
    Leaving {
        calendars: calendars.map(name),
        contacts: contacts.map(name),
        stars: 0,
    }
}

/// The words the owner approved, and the same for one of the two or for two servers.
#[test]
fn the_question_names_what_leaves_and_where_it_stays() {
    let (dav, cards) = (Some("dav.example.org"), Some("cards.example.net"));
    let end = "but my-mail doesn't show it in this account any more.";
    let of = |calendars, contacts| cards::about_leaving(&leaving(calendars, contacts));
    let both = of(dav, dav);
    assert_eq!(both.title, "Your other calendars leave my-mail");
    assert_eq!(both.act, "Set it up anyway…");
    assert_eq!(
        both.text,
        format!(
            "This account's calendars and contacts come from dav.example.org. With your own Google client they come from Google. \
             Nothing is deleted at dav.example.org, {end}"
        )
    );
    let apart = of(dav, cards);
    assert_eq!(apart.title, both.title);
    assert_eq!(
        apart.text,
        format!(
            "This account's calendars come from dav.example.org, and its contacts from cards.example.net. With your own Google \
             client they come from Google. Nothing is deleted at dav.example.org and cards.example.net, {end}"
        )
    );
    let calendars = of(dav, None);
    assert_eq!(calendars.title, both.title);
    assert!(
        calendars
            .text
            .starts_with("This account's calendars come from dav.example.org. ")
    );
    let contacts = of(None, cards);
    assert_eq!(contacts.title, "Your other contacts leave my-mail");
    assert!(
        contacts
            .text
            .starts_with("This account's contacts come from cards.example.net. ")
    );
    assert_eq!(of(None, None), cards::Question::default());

    // Stars that no server has are named, when there are some.
    for (stars, words) in [
        (1, "1 star that is only on this computer goes with them."),
        (2, "2 stars that are only on this computer go with them."),
    ] {
        let with_stars = Leaving {
            stars,
            ..leaving(None, cards)
        };
        let text = cards::about_leaving(&with_stars).text;
        assert_eq!(text, format!("{} {words}", contacts.text));
    }
}

#[test]
fn servers_that_came_since_are_asked_about_on_the_card() {
    let account = AccountSummary {
        server: Some("imap.gmail.com".to_owned()),
        ..club()
    };
    let mut view = AddingView::default();
    view.set_up_own_client(&account, Leaving::default());
    let leaving = leaving(Some("dav.example.org"), None);
    told(&mut view, &AddingState::OthersLeave(leaving));
    assert_eq!(view.card().state, "others-leave");
    assert_eq!(view.card().title, "Your other calendars leave my-mail");
    // The safe answer comes first, and is no main button.
    assert_eq!(actions(&view), [action::CANCEL, action::SET_UP_ANYWAY]);
    assert_eq!(
        sent(&press(&mut view, action::SET_UP_ANYWAY)),
        [&AddingCommand::SetUpAnyway]
    );
    let cancelled = press(&mut view, action::CANCEL);
    assert_eq!(sent(&cancelled), [&AddingCommand::Cancel]);
}

#[test]
fn servers_that_lead_to_another_mailbox_say_what_would_be_lost() {
    let account = club();
    let mut view = AddingView::default();
    let effects = view.change_servers(&account);
    assert_eq!(
        sent(&effects),
        [&AddingCommand::ChangeServers {
            account: account.id
        }]
    );
    told(
        &mut view,
        &AddingState::WouldLose {
            account: account.clone(),
            losses: Losses {
                changes: 1,
                snoozed: 3,
                ..Losses::default()
            },
        },
    );
    let lines: Vec<_> = view.card().lines.iter().map(|line| &*line.label).collect();
    assert_eq!(
        lines,
        [
            "1 change that hasn't reached the server is lost",
            "3 snoozed messages stay in the old mailbox"
        ]
    );
    assert_eq!(
        sent(&press(&mut view, action::CHANGE_ANYWAY)),
        [&AddingCommand::ChangeAnyway]
    );
    let effects = told(
        &mut view,
        &AddingState::ServersChanged {
            account: account.clone(),
            is_other_mailbox: true,
        },
    );
    assert_eq!(effects, [Effect::Finished(Some(account.id))]);
}

#[test]
fn the_rest_of_the_cards_offer_a_way_on() {
    let states = [
        (
            AddingState::NotFound {
                domain: "example.org".to_owned(),
                asked_thunderbird: false,
            },
            "not-found",
        ),
        (
            AddingState::InsideNetwork {
                domain: "example.org".to_owned(),
                incoming: Some(server("mail.", "example.org")),
                outgoing: None,
            },
            "inside-network",
        ),
        (
            AddingState::Offline {
                retries_when_online: true,
            },
            "offline",
        ),
        (AddingState::NetworkSignIn, "network-sign-in"),
        (AddingState::KeyringLocked, "keyring-locked"),
        (AddingState::NoKeyring, "no-keyring"),
        (
            AddingState::NoCertificates {
                details: "x".to_owned(),
            },
            "failed",
        ),
        (
            AddingState::Local {
                problem: LocalProblem::Keyring,
                details: "x".to_owned(),
            },
            "keyring-refused",
        ),
        (
            AddingState::Local {
                problem: LocalProblem::Storage,
                details: "x".to_owned(),
            },
            "storage-failed",
        ),
    ];
    for (state, name) in states {
        let mut view = started("club@example.org");
        told(&mut view, &state);
        assert_eq!(view.card().state, name);
        let first = actions(&view)[0];
        assert!(!press(&mut view, first).is_empty(), "{name}");
    }
}

#[test]
fn the_link_for_another_browser_can_be_copied() {
    let mut view = started("sam@gmail.com");
    for browser_failed in [false, true] {
        told(
            &mut view,
            &AddingState::AtGoogle {
                url: "https://accounts.google.com/x".to_owned(),
                browser_failed,
            },
        );
        assert_eq!(
            view.copy(),
            [Effect::Copy("https://accounts.google.com/x".to_owned())]
        );
    }
    assert_eq!(view.copy_details(), [] as [Effect; 0]);
}

/// A forged server for outgoing mail gets the password as well, so its name is in the sentence and not only in the box.
#[test]
fn every_name_the_password_goes_to_is_in_the_sentence() {
    let confirm = |incoming: &str, outgoing: &str| {
        let server = |before: &str, domain: &str| ServerName {
            before: before.to_owned(),
            domain: domain.to_owned(),
        };
        let AddingState::Password(card) = password() else {
            unreachable!("password() is one");
        };
        let mut view = AddingView::default();
        told(
            &mut view,
            &AddingState::Password(PasswordCard {
                confirm: Some(ConfirmServers {
                    incoming: server("imap.", incoming),
                    outgoing: server("smtp.", outgoing),
                    is_elsewhere: true,
                }),
                ..card
            }),
        );
        view.card().text.clone()
    };
    assert_eq!(
        confirm("example.net", "example.net"),
        "example.org says that its mail is at example.net. Go on only if you know that name: your password goes there."
    );
    assert_eq!(
        confirm("example.net", "example.com"),
        "example.org says that its mail is at example.net and example.com. Go on only if you know both names: your password \
         goes to both."
    );
}

/// The second press of a double click lands on the next question.
#[test]
fn a_double_click_is_one_yes() {
    let one = Fingerprint::of(b"one");
    let two = Fingerprint::of(b"two");
    let mut view = after(&failed(ServerProblem::LocalProgram { fingerprint: one }));
    let first = press(&mut view, action::TRUST);
    assert_eq!(sent(&first), [&AddingCommand::TrustProgram(one)]);
    told(&mut view, &checking(CheckSteps::default()));
    for problem in [
        ServerProblem::LocalProgram { fingerprint: two },
        ServerProblem::CertificateChanged { fingerprint: two },
    ] {
        told(&mut view, &failed(problem));
        let second = press_when(&mut view, action::TRUST, Press::at_once());
        assert_eq!(second, [], "nobody had time to read it");
        assert!(
            view.card()
                .buttons
                .iter()
                .any(|(id, _)| *id == action::TRUST)
        );
        // The way out needs no wait, and a yes to what was read names what was shown.
        let read = press(&mut view, action::TRUST);
        assert_eq!(sent(&read), [&AddingCommand::TrustProgram(two)]);
    }
    let cancelled = press_when(&mut view, action::CANCEL, Press::at_once());
    assert_eq!(sent(&cancelled), [&AddingCommand::Cancel]);
}
