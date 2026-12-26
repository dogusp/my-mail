//! The contacts as the third place of the window (DESIGN §3.37, §3.38), end to end and with the keyboard alone: the app on a desk of
//! its own ([`desk`]) with an account at a made-up Microsoft, one at a made-up Google and one with a mail server and a `CardDAV`
//! server beside it, all on this computer.

// The desk is a Linux desktop of its own: D-Bus, X11 or Wayland, and a Secret Service.
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

#[path = "../../crates/imap/tests/common/mod.rs"]
mod common;
mod desk;

use std::net::Ipv4Addr;
use std::num::NonZeroU16;
use std::sync::Arc;
use std::time::Duration;

use common::{EVERYTHING, Fake};
use desk::fake::MAIN_FOLDER;
use desk::pointer::Eyes;
use desk::{Answer, App, Desk, first_sign_in, keysym};
use my_mail_auth::{AccountSecret, Ask, CredentialStore, GoogleClientSecret};
use my_mail_dav::fake::{FakeDav, Manner, PASSWORD, USER};
use my_mail_gmail::fake::FakeGmail;
use my_mail_gmail::sign_in::scope::{GMAIL, Scope};
use my_mail_google::fake::FakeGoogle;
use my_mail_model::{
    AppRegistration, ConfirmedFolders, DavOrigin, DavServer, DavServers, DisplayName, Encryption,
    Identity, MailServer, MailServers, NewAccess, NewAccount, Origin, Permissions,
};
use my_mail_net::Fingerprint;
use my_mail_store::Store;
use secrecy::SecretString;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::crypto::aws_lc_rs;
use tokio_rustls::rustls::pki_types::PrivateKeyDer;

const GOOGLE_CONTACTS: Scope = Scope::new("https://www.googleapis.com/auth/contacts");

const F2: u32 = 0xffbf;

/// What can be undone is held back for a minute.
const UNTIL_SENT: Duration = Duration::from_secs(120);

const fn key(letter: u8) -> u32 {
    letter as u32
}

/// The two further providers. Microsoft is the desk's own.
struct Servers {
    google: FakeGoogle,
    dav: FakeDav,
    _gmail: FakeGmail,
    _imap: Fake,
}

/// A mail server with a certificate of its own, and what one knows it by.
fn mail_server(desk: &Desk) -> (Fake, NonZeroU16, [u8; 32]) {
    let made = rcgen::generate_simple_self_signed(["127.0.0.1".to_owned()]).unwrap();
    let fingerprint = *Fingerprint::of(made.cert.der()).as_bytes();
    let key = PrivateKeyDer::Pkcs8(made.signing_key.serialize_der().into());
    let config = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![made.cert.der().clone()], key)
        .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let imap = Fake::with_mails(EVERYTHING, 3);
    PASSWORD.clone_into(&mut imap.state().password);
    let listener = desk
        .runtime
        .block_on(TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))
        .unwrap();
    let port = NonZeroU16::new(listener.local_addr().unwrap().port()).unwrap();
    let fake = imap.clone();
    desk.runtime.spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (acceptor, fake) = (acceptor.clone(), fake.clone());
            tokio::spawn(async move {
                if let Ok(stream) = acceptor.accept(stream).await {
                    fake.serve(stream).await;
                }
            });
        }
    });
    (imap, port, fingerprint)
}

/// The people at each of the three. Lena is at two of them.
fn fill(desk: &Desk, google: &FakeGoogle, dav: &FakeDav) {
    let mut mailbox = desk.graph.mailbox();
    let contacts = mailbox.contacts();
    contacts.put(
        MAIN_FOLDER,
        &json!({
            "displayName": "Lena Fischer", "givenName": "Lena", "surname": "Fischer",
            "companyName": "Example Ltd", "jobTitle": "Designer",
            "emailAddresses": [{"name": "Lena", "address": "lena@example.com"}],
            "mobilePhone": "+49 170 555 0142", "personalNotes": "Prefers mornings",
        }),
    );
    contacts.put(
        MAIN_FOLDER,
        &json!({
            "displayName": "Tom Becker", "givenName": "Tom", "surname": "Becker",
            "emailAddresses": [{"name": "Tom", "address": "tom@example.com"}],
        }),
    );
    // The same person twice, in one account.
    contacts.put(
        MAIN_FOLDER,
        &json!({
            "displayName": "Tom J. Becker", "givenName": "Tom J.", "surname": "Becker",
            "companyName": "Example Ltd",
            "emailAddresses": [{"name": "Tom", "address": "tom@example.com"}],
        }),
    );
    google.put_person(
        "people/c1",
        &json!({
            "names": [{"givenName": "Lena", "familyName": "Fischer"}],
            "emailAddresses": [{"value": "lena@example.com"}],
            "birthdays": [{"date": {"month": 3, "day": 14}}],
        }),
    );
    google.put_person(
        "people/c2",
        &json!({
            "names": [{"givenName": "Nora", "familyName": "Haas"}],
            "emailAddresses": [{"value": "nora@example.net"}],
        }),
    );
    dav.put(
        "people",
        "mateo.vcf",
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:mateo-uid\r\nN:Silva;Mateo;;;\r\nFN:Mateo Silva\r\n\
         EMAIL:mateo@example.org\r\nEND:VCARD\r\n",
    );
}

fn new_account(identity: Identity, address: &str, name: &str, access: NewAccess) -> NewAccount {
    NewAccount {
        identity,
        address: address.parse().unwrap(),
        display_name: DisplayName::new(name),
        registration: AppRegistration::MyMail,
        access,
        capabilities: None,
        permissions: Permissions::default(),
        folders: ConfirmedFolders::default(),
    }
}

/// The accounts at Google and at the mail server, as if they had been added before.
fn add_accounts(desk: &Desk, gmail: &FakeGmail, port: NonZeroU16, pinned: [u8; 32]) {
    let subject = Identity::Google("100000000000000000001".parse().unwrap());
    let mut google = new_account(
        subject.clone(),
        "ada@example.net",
        "Ada Example",
        NewAccess::Gmail,
    );
    let scopes = [GMAIL, GOOGLE_CONTACTS];
    google.permissions = Permissions::new(&scopes.map(|scope| scope.as_str()).join(" "));
    let client = gmail.client();
    let mut google_secret = AccountSecret::of_refresh_token(gmail.signed_in_before(&scopes));
    google_secret.google_client = Some(GoogleClientSecret {
        id: client.id().to_owned(),
        secret: client.expose_secret().map(SecretString::from),
    });

    let server = |encryption| {
        let server = MailServer::new("127.0.0.1", port, encryption, USER).unwrap();
        server.with_pinned(Some(pinned))
    };
    let mail = MailServers::new(
        server(Encryption::Tls),
        server(Encryption::Tls),
        Origin::Typed,
    );
    let book = DavServer::new("https://dav.example.org/dav/", USER, DavOrigin::Typed).unwrap();
    let dav = DavServers {
        calendars: None,
        contacts: Some(book.clone()),
    };
    let own = AccountSecret::of_mail(&mail, SecretString::from(PASSWORD), None)
        .with_dav(&dav, &book, None);
    let mailbox = Identity::from(mail.mailbox());
    let access = NewAccess::Imap {
        mail: Box::new(mail),
        dav: Box::new(dav),
    };
    let at_server = new_account(mailbox.clone(), USER, "Ann Example", access);

    let connection = desk.connection();
    let folder = desk.folder.join("data").join("my-mail");
    desk.runtime.block_on(async move {
        let keyring = CredentialStore::on_connection(connection).await.unwrap();
        for (identity, secret) in [(subject, google_secret), (mailbox, own)] {
            keyring
                .save_secret(&identity, &secret, Ask::Nobody)
                .await
                .unwrap();
        }
        let store = Store::open(folder).await.unwrap();
        store.add_account(google).await.unwrap();
        store.add_account(at_server).await.unwrap();
        store.close().await.unwrap();
    });
}

/// A desk with the three accounts; Microsoft's was signed in at the first start and has not been asked for its contacts.
fn desk_with_three(size: (u32, u32)) -> Option<(Desk, Servers)> {
    let mut desk = Desk::with_screen(size)?;
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    app.quit();

    let (google, gmail, dav) = desk.runtime.block_on(async {
        (
            FakeGoogle::start().await,
            FakeGmail::start().await,
            FakeDav::start(Manner::default()).await,
        )
    });
    google.know_gmail();
    dav.set_password(PASSWORD);
    fill(&desk, &google, &dav);
    let (imap, port, pinned) = mail_server(&desk);
    add_accounts(&desk, &gmail, port, pinned);

    let [calendar, contacts] = google.addresses();
    let google_at = [gmail.url(), gmail.url(), calendar, contacts].map(String::from);
    let network = dav.network();
    let root = desk.folder.join("root.der");
    std::fs::write(&root, &network.root).unwrap();
    let ports: Vec<String> = network
        .ports
        .iter()
        .map(|(of, stands)| format!("{of}:{stands}"))
        .collect();
    desk.servers = vec![
        (my_mail::TEST_GOOGLE_VAR, google_at.join(" ")),
        (
            my_mail::TEST_DAV_VAR,
            format!("{} {} {}", network.dns, ports.join(","), root.display()),
        ),
    ];
    let servers = Servers {
        google,
        dav,
        _gmail: gmail,
        _imap: imap,
    };
    Some((desk, servers))
}

fn start(desk: &Desk) -> App {
    let mut app = desk.app();
    app.expect("accounts shown count=3");
    app.focus("messageList");
    app
}

/// Types also capitals and what an address has.
fn write(app: &App, text: &str) {
    for letter in text.bytes() {
        match letter {
            b'A'..=b'Z' => app.press(&[keysym::SHIFT, key(letter.to_ascii_lowercase())]),
            b'@' => app.press(&[keysym::SHIFT, key(b'2')]),
            _ => app.press(&[key(letter)]),
        }
    }
}

/// The contacts, with the keyboard on the list.
fn open_contacts(app: &mut App) {
    app.press(&[keysym::CONTROL, key(b'3')]);
    app.focus("contactsList");
}

/// Presses a key once and waits for where the keyboard goes.
fn step(app: &mut App, keys: &[u32], item: &str) {
    app.press(keys);
    app.focus(item);
}

/// Tab until the keyboard is on `item`.
fn tab_to(app: &mut App, item: &str) {
    for _ in 0..40 {
        app.press(&[keysym::TAB]);
        let moved = app.expect("focus moved item=");
        if moved.contains(&format!("item={item} ")) {
            return;
        }
    }
    panic!("Tab never reaches {item}");
}

/// "Allow contacts", at the foot of the list: Microsoft is asked in the browser, and its people come.
fn allow_contacts(desk: &Desk, app: &mut App) {
    desk.answers.lock().unwrap().push(Answer::Contacts);
    step(app, &[keysym::SHIFT, keysym::TAB], "action-later");
    step(app, &[keysym::SHIFT, keysym::TAB], "action-allow");
    app.press(&[keysym::RETURN]);
    app.expect_each(&[
        "kind=\"Permissions\"",
        &listed(5),
        "focus moved item=contactsList ",
    ]);
}

/// So many people show, each under a letter of their own but one.
fn listed(people: u32) -> String {
    format!("contacts shown state=\"ready\" rows={}", people + 4)
}

/// Opens the form and has the keyboard in its first field.
fn open_form(app: &mut App, keys: &[u32]) {
    app.press(keys);
    app.expect_each(&[
        "focus moved item=fieldInput ",
        "contact form shown state=\"ready\"",
    ]);
}

fn save(app: &mut App) {
    step(app, &[keysym::CONTROL, key(b's')], "contactsList");
}

/// Opens the choice of the page's toolbar that is `at` places after "Edit".
fn choose(app: &mut App, at: usize) {
    const TOOLS: [&str; 4] = ["edit", "groups", "delete", "more"];
    step(app, &[keysym::RETURN], "contactTool-edit");
    for tool in &TOOLS[1..=at] {
        step(app, &[keysym::RIGHT], &format!("contactTool-{tool}"));
    }
    app.press(&[keysym::RETURN]);
}

/// Waits until Microsoft has this about a contact.
fn microsoft_has(desk: &Desk, id: &str, property: &str, value: &Value) {
    desk.wait_until("Microsoft has the change", |desk| {
        let mut mailbox = desk.graph.mailbox();
        let contacts = mailbox.contacts();
        contacts.has(id) && contacts.property(id, property) == *value
    });
}

fn count_at_microsoft(desk: &Desk) -> usize {
    desk.graph.mailbox().contacts().count()
}

/// The desk's name in a picture's: every size and system has its own.
fn pictured(desk: &Desk, name: &str) {
    let system = if desk.is_wayland() { "wayland" } else { "x11" };
    let theme = std::env::var("MY_MAIL_THEME").unwrap_or_else(|_| "light".to_owned());
    desk.picture(&format!("{name}-{system}-{theme}"));
}

/// Makes, changes, groups, stars and deletes somebody, and every server has it.
#[test]
fn people_are_kept_with_the_keyboard() {
    let Some((mut desk, servers)) = desk_with_three((1280, 800)) else {
        return;
    };
    let eyes = Eyes::open(&mut desk);
    let mut app = start(&desk);
    open_contacts(&mut app);
    pictured(&desk, "asked");
    allow_contacts(&desk, &mut app);
    // Lena is at Microsoft and at Google, and one row. The letters are capitals.
    if let Some(eyes) = &eyes {
        assert!(eyes.sees(&desk, "Shown as one."));
        assert!(eyes.names(&desk).iter().any(|name| name == "L"));
    }
    pictured(&desk, "people");

    // Somebody new, kept where the user's first account is.
    open_form(&mut app, &[keysym::CONTROL, key(b'n')]);
    write(&app, "Priya");
    step(&mut app, &[keysym::TAB], "fieldInput");
    write(&app, "Raman");
    pictured(&desk, "form");
    save(&mut app);
    app.expect_each(&["contact page shown what=\"person\" fields=0"]);
    microsoft_has(&desk, "contact-4", "displayName", &json!("Priya Raman"));

    // Her company.
    open_form(&mut app, &[F2]);
    step(&mut app, &[keysym::TAB], "fieldInput");
    step(&mut app, &[keysym::TAB], "fieldInput");
    write(&app, "Example Ltd");
    save(&mut app);
    microsoft_has(&desk, "contact-4", "companyName", &json!("Example Ltd"));
    assert_eq!(
        desk.graph
            .mailbox()
            .contacts()
            .property("contact-4", "displayName"),
        json!("Priya Raman"),
        "and nothing else"
    );

    // A group that was not there.
    choose(&mut app, 1);
    app.focus("groupField");
    write(&app, "Board");
    step(&mut app, &[keysym::RETURN], "fieldInput");
    pictured(&desk, "groups");
    step(&mut app, &[keysym::RETURN], "contactTool-groups");
    microsoft_has(&desk, "contact-4", "categories", &json!(["Board"]));

    // The star.
    step(&mut app, &[keysym::TAB], "contactPageStar");
    app.press(&[keysym::SPACE]);
    app.expect("favourite=true");
    pictured(&desk, "star");
    // `Esc` would first close the star's hint, if that has come by now.
    step(&mut app, &[keysym::ALT, keysym::LEFT], "contactsList");

    // Deleted, and there again before any server heard of it.
    app.press(&[keysym::DELETE]);
    app.expect_each(&[&listed(5), "undoable=true"]);
    pictured(&desk, "deleted");
    app.press(&[keysym::CONTROL, keysym::Z]);
    app.expect(&listed_with(6, 5));
    assert_eq!(count_at_microsoft(&desk), 4);
    // An address book of the mail server is written, too.
    app.press(&[keysym::HOME]);
    app.press(&[keysym::DOWN]);
    app.expect("contact page shown what=\"person\" fields=1");
    open_form(&mut app, &[F2]);
    write(&app, "x");
    save(&mut app);
    desk.wait_until("Mateo is changed at his server", |_| {
        let card = servers.dav.text("people", "mateo.vcf");
        card.is_some_and(|card| card.contains("N:Silva;Mateox;"))
    });
    // Lena goes at both, once Undo is over.
    app.press(&[keysym::HOME]);
    app.expect("contact page shown what=\"person\" fields=4");
    app.press(&[keysym::DELETE]);
    app.expect("undoable=true");
    desk.wait_up_to(UNTIL_SENT, "she is gone at both", |desk| {
        count_at_microsoft(desk) == 3 && servers.google.person("people/c1").is_none()
    });
    assert!(servers.google.person("people/c2").is_some());
    app.quit();
}

/// The same with a letter more in the list.
fn listed_with(people: u32, letters: u32) -> String {
    format!("contacts shown state=\"ready\" rows={}", people + letters)
}

/// What is typed is lost neither by closing the form, nor without a network, nor when the server refuses it.
#[test]
fn nothing_typed_is_lost() {
    let Some((mut desk, _servers)) = desk_with_three((1280, 800)) else {
        return;
    };
    let eyes = Eyes::open(&mut desk);
    let mut app = start(&desk);
    app.expected_warnings
        .push("a change to contacts did not go through");
    open_contacts(&mut app);
    allow_contacts(&desk, &mut app);

    // Closed by mistake.
    open_form(&mut app, &[keysym::CONTROL, key(b'n')]);
    write(&app, "Someone");
    step(&mut app, &[keysym::ESCAPE], "contactsList");
    app.expect("undoable=true");
    pictured(&desk, "discarded");
    open_form(&mut app, &[keysym::CONTROL, keysym::Z]);
    write(&app, "Else");
    save(&mut app);
    microsoft_has(&desk, "contact-4", "displayName", &json!("SomeoneElse"));

    // Without a network.
    desk.network(false);
    app.expect("the network changed connectivity=Offline");
    open_form(&mut app, &[F2]);
    step(&mut app, &[keysym::TAB], "fieldInput");
    write(&app, "Offline");
    save(&mut app);
    if let Some(eyes) = &eyes {
        desk.wait_until("the account says so", |desk| {
            eyes.sees(desk, "changes are waiting to be saved")
        });
        assert!(eyes.sees(&desk, "1 change waiting"));
    }
    pictured(&desk, "offline");
    assert_eq!(
        desk.graph
            .mailbox()
            .contacts()
            .property("contact-4", "surname"),
        Value::Null
    );
    desk.network(true);
    microsoft_has(&desk, "contact-4", "surname", &json!("Offline"));

    // Refused for good.
    let trouble = desk::fake::Trouble::Refused(400, "ErrorInvalidRequest");
    desk.graph.mailbox().write_fails("PATCH", 99, trouble);
    open_form(&mut app, &[F2]);
    step(&mut app, &[keysym::TAB], "fieldInput");
    step(&mut app, &[keysym::TAB], "fieldInput");
    write(&app, "Refused");
    save(&mut app);
    // It is tried a few times before the user hears of it.
    app.patience = UNTIL_SENT;
    app.expect("toast shown");
    pictured(&desk, "refused");
    if let Some(eyes) = &eyes {
        assert!(eyes.sees(&desk, "Couldn't save SomeoneElse Offline."));
        assert!(eyes.sees(&desk, "not saved"));
    }
    app.quit();
}

/// Two of one account that are the same are offered, and made one when the user says so.
#[test]
fn two_that_are_the_same_become_one() {
    let Some((desk, _servers)) = desk_with_three((1280, 800)) else {
        return;
    };
    let mut app = start(&desk);
    open_contacts(&mut app);
    allow_contacts(&desk, &mut app);
    app.press(&[keysym::END]);
    app.expect("contact page shown what=\"person\"");
    choose(&mut app, 3);
    app.focus("menu-find-duplicates");
    app.press(&[keysym::RETURN]);
    app.focus_and_rest("twinsJoin");
    pictured(&desk, "twins");
    app.press(&[keysym::RETURN]);
    app.expect("undoable=true");
    pictured(&desk, "joined");
    desk.wait_up_to(UNTIL_SENT, "there is one of them", |desk| {
        count_at_microsoft(desk) == 2
    });
    microsoft_has(&desk, "contact-2", "companyName", &json!("Example Ltd"));
    app.quit();
}

/// The name of a sender opens who that is, and "Add to contacts" keeps them.
#[test]
fn a_sender_is_kept_from_the_small_card() {
    let Some((desk, _servers)) = desk_with_three((1280, 800)) else {
        return;
    };
    let mut app = start(&desk);
    open_contacts(&mut app);
    allow_contacts(&desk, &mut app);
    step(&mut app, &[keysym::CONTROL, key(b'1')], "messageList");
    app.press(&[keysym::DOWN]);
    app.expect("body=\"text\"");
    step(&mut app, &[keysym::RETURN], "readingScroller");
    step(&mut app, &[keysym::TAB], "senderRow");
    app.press(&[keysym::RETURN]);
    app.expect_each(&[
        "person card shown actions=2",
        "focus moved item=action-write ",
    ]);
    pictured(&desk, "card");
    step(&mut app, &[keysym::TAB], "action-add");
    app.press(&[keysym::RETURN]);
    app.expect_each(&["focus moved item=senderRow ", "toast shown"]);
    microsoft_has(&desk, "contact-4", "displayName", &json!("Someone"));
    // Known now.
    app.press(&[keysym::RETURN]);
    app.expect("person card shown");
    pictured(&desk, "card-known");
    step(&mut app, &[keysym::ESCAPE], "senderRow");
    app.quit();
}

/// Where there is room for one of the three places, each is reached and left with the keys.
#[test]
fn there_is_one_place_at_a_time_in_a_narrow_window() {
    let Some((desk, _servers)) = desk_with_three((500, 700)) else {
        return;
    };
    let mut app = start(&desk);
    open_contacts(&mut app);
    pictured(&desk, "narrow-list");
    step(&mut app, &[keysym::RETURN], "backToContacts");
    pictured(&desk, "narrow-page");
    open_form(&mut app, &[F2]);
    pictured(&desk, "narrow-form");
    step(&mut app, &[keysym::ESCAPE], "backToContacts");
    step(&mut app, &[keysym::ESCAPE], "contactsList");
    app.quit();
}

/// A group of the contacts, and somebody only the organisation's directory knows, are written to from the keyboard. The directory is asked
/// when its line is pressed, not before.
#[test]
fn a_group_and_a_colleague_are_written_to_with_the_keyboard() {
    let Some((mut desk, _servers)) = desk_with_three((1280, 800)) else {
        return;
    };
    {
        let mut mailbox = desk.graph.mailbox();
        for id in ["contact-1", "contact-2"] {
            let group = json!({"categories": ["Platform team"]});
            mailbox.contacts().change_elsewhere(id, &group);
        }
        mailbox.directory().push(json!({
            "id": "p1", "displayName": "Priya Shah", "givenName": "Priya", "surname": "Shah",
            "mail": "priya@example.com", "jobTitle": "Lawyer",
        }));
    }
    let Some(eyes) = Eyes::open(&mut desk) else {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must have at-spi2-core for this test"
        );
        eprintln!("skipped: at-spi2-core is not installed");
        return;
    };
    let mut app = start(&desk);
    open_contacts(&mut app);
    allow_contacts(&desk, &mut app);
    step(&mut app, &[keysym::CONTROL, key(b'1')], "messageList");
    app.press(&[keysym::CONTROL, key(b'n')]);
    app.expect("writing windows shown windows=1");
    app.keys.as_mut().unwrap().go_to_new_window();
    app.focus("toInput");

    // The group is the only one it could be, and Enter takes it.
    write(&app, "plat");
    desk.wait_until("the group is suggested", |desk| {
        eyes.sees(desk, "Platform team, Group")
    });
    pictured(&desk, "write-group");
    app.press(&[keysym::RETURN]);
    step(&mut app, &[keysym::LEFT], "toChip0");
    eyes.hears("Platform team, group of 2");
    // Its people, and back to the chip.
    step(&mut app, &[keysym::RETURN], "menu-show-people");
    app.press(&[keysym::RETURN]);
    app.focus("peopleList");
    pictured(&desk, "write-group-people");
    step(&mut app, &[keysym::ESCAPE], "toChip0");
    step(&mut app, &[keysym::RIGHT], "toInput");

    // Nobody of the contacts is called so. The browser asks once, and then the directory answers.
    write(&app, "pri");
    let line = "Search example.com for “pri”";
    desk.wait_until("the directory is offered", |desk| eyes.sees(desk, line));
    assert!(!eyes.sees(&desk, "Priya Shah"), "nobody asked it");
    app.press(&[keysym::DOWN]);
    app.press(&[keysym::RETURN]);
    desk.wait_until("the colleague is found", |desk| {
        eyes.sees(desk, "Priya Shah, priya@example.com, example.com")
    });
    pictured(&desk, "write-directory");
    app.press(&[keysym::RETURN]);
    step(&mut app, &[keysym::LEFT], "toChip1");
    eyes.hears("Priya Shah");
    step(&mut app, &[keysym::RIGHT], "toInput");
    pictured(&desk, "write-chips");

    // Everybody of the group gets the mail, each by an address of their own.
    tab_to(&mut app, "subjectInput");
    write(&app, "plan");
    app.press(&[keysym::CONTROL, keysym::RETURN]);
    app.expect("writing windows shown windows=0");
    desk.wait_up_to(UNTIL_SENT, "the mail is sent", |desk| {
        desk.graph.mailbox().wrote("/send") == 1
    });
    let people = {
        let mailbox = desk.graph.mailbox();
        let mut messages = mailbox.messages.values();
        let sent = messages.find(|message| message.folder == "f-sent");
        sent.expect("it is in Sent Items").properties["toRecipients"].clone()
    };
    let people = people.as_array().unwrap().iter();
    let mut to: Vec<&str> = people
        .map(|one| one["emailAddress"]["address"].as_str().unwrap())
        .collect();
    to.sort_unstable();
    assert_eq!(
        to,
        ["lena@example.com", "priya@example.com", "tom@example.com"]
    );
    app.quit();
}
