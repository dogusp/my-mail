//! An account at a mail server, added through the approved cards (DESIGN §3.32 to §3.34), end to end: the app on a desk of its own
//! ([`desk`]), with IMAP and SMTP behind real TLS on this computer. Its certificate is its own, as that of a mail program on
//! this computer is, so the card that compares it is part of the way.

// The desk is a Linux desktop of its own: D-Bus, X11 or Wayland, and a Secret Service.
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

#[path = "../../crates/imap/tests/common/mod.rs"]
mod common;
mod desk;

use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{EVERYTHING, Fake, Folder};
use desk::{App, Desk, keysym};
use my_mail_model::ConfirmedFolders;
use my_mail_store::{SentCopies, Store};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::crypto::aws_lc_rs;
use tokio_rustls::rustls::pki_types::PrivateKeyDer;

const PASSWORD: &str = "made-up-word";

/// The two servers, and what the one for outgoing mail was told.
struct Servers {
    imap: Fake,
    imap_port: u16,
    smtp_port: u16,
    told: Arc<Mutex<Vec<String>>>,
}

fn acceptor() -> TlsAcceptor {
    let made = rcgen::generate_simple_self_signed(["127.0.0.1".to_owned()]).unwrap();
    let key = PrivateKeyDer::Pkcs8(made.signing_key.serialize_der().into());
    let config = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![made.cert.der().clone()], key)
        .unwrap();
    TlsAcceptor::from(Arc::new(config))
}

fn listen(desk: &Desk) -> (TcpListener, u16) {
    let listener = desk
        .runtime
        .block_on(TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    (listener, port)
}

fn servers(desk: &Desk) -> Servers {
    let imap = Fake::with_mails(EVERYTHING, 3);
    PASSWORD.clone_into(&mut imap.state().password);
    // Where this server keeps sent mail and junk nobody can tell by their names.
    for name in ["Letters", "Scrap"] {
        imap.state()
            .folders
            .insert(name.to_owned(), Folder::new(""));
    }
    let (acceptor_in, acceptor_out) = (acceptor(), acceptor());
    let (listener, imap_port) = listen(desk);
    let fake = imap.clone();
    desk.runtime.spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (acceptor, fake) = (acceptor_in.clone(), fake.clone());
            tokio::spawn(async move {
                if let Ok(stream) = acceptor.accept(stream).await {
                    fake.serve(stream).await;
                }
            });
        }
    });
    let (listener, smtp_port) = listen(desk);
    let told = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&told);
    desk.runtime.spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (acceptor, kept) = (acceptor_out.clone(), Arc::clone(&kept));
            tokio::spawn(async move {
                let Ok(stream) = acceptor.accept(stream).await else {
                    return;
                };
                let mut stream = BufReader::new(stream);
                let _ = stream.write_all(b"220 ready\r\n").await;
                let mut line = String::new();
                while stream.read_line(&mut line).await.is_ok_and(|read| read > 0) {
                    let verb = line
                        .split_whitespace()
                        .next()
                        .unwrap_or_default()
                        .to_uppercase();
                    kept.lock().unwrap().push(verb.clone());
                    let answer = match &*verb {
                        "EHLO" => "250-here\r\n250-SIZE 1000000\r\n250 AUTH PLAIN\r\n",
                        "AUTH" => "235 welcome\r\n",
                        "QUIT" => "221 bye\r\n",
                        _ => "250 ok\r\n",
                    };
                    if stream.write_all(answer.as_bytes()).await.is_err() {
                        return;
                    }
                    line.clear();
                }
            });
        }
    });
    Servers {
        imap,
        imap_port,
        smtp_port,
        told,
    }
}

fn adding(state: &str) -> String {
    format!("adding an account state=\"{state}\"")
}

/// Another text in place of the field's; the next Tab stop then.
fn replace(app: &mut App, text: &str) {
    app.press(&[keysym::CONTROL, u32::from(b'a')]);
    app.type_text(text);
}

fn next(app: &mut App, item: &str) {
    app.press(&[keysym::TAB]);
    app.focus(item);
}

fn type_address(app: &App, name: &str, domain: &str) {
    app.type_text(name);
    app.press(&[keysym::SHIFT, u32::from(b'2')]);
    app.type_text(domain);
}

/// From the first start to "Your mail servers" with this computer's two ports typed in, the password last.
fn enter_servers(app: &mut App, servers: &Servers, password: &str) {
    app.expect("screen shown screen=\"first-start\"");
    app.focus("fieldInput");
    // One whose servers are known, so that nobody's name server is asked.
    type_address(app, "ann", "fastmail.com");
    next(app, "continueWithAddress");
    for kind in [
        "microsoft",
        "google",
        "yahoo",
        "icloud",
        "fastmail",
        "other",
    ] {
        next(app, &format!("kind-{kind}"));
    }
    app.press(&[keysym::RETURN]);
    app.expect(&adding("by-hand"));
    app.focus("fieldInput");
    replace(app, "127.0.0.1");
    next(app, "fieldInput");
    replace(app, &servers.imap_port.to_string());
    // The encryption stays as it is; the server knows its user by another name.
    app.press(&[keysym::TAB]);
    next(app, "fieldInput");
    app.press(&[keysym::CONTROL, u32::from(b'a')]);
    type_address(app, "ann", "example.org");
    next(app, "fieldInput");
    app.type_text(password);
    next(app, "showPassword");
    next(app, "fieldInput");
    replace(app, "127.0.0.1");
    next(app, "fieldInput");
    replace(app, &servers.smtp_port.to_string());
}

/// So long somebody looks at a certificate: a yes that comes with the question counts for nothing.
const READ: Duration = Duration::from_millis(1500);

/// The two servers have a certificate each, so there are two to compare: a yes is for the one on the card. The key is still held when the
/// second comes, which takes a yes of its own.
fn trust_both(app: &mut App) {
    let shown = |app: &mut App| {
        app.expect(&adding("trust-program"));
        app.focus("button-trust");
    };
    shown(app);
    std::thread::sleep(READ);
    app.hold(keysym::RETURN, 2 * READ);
    app.expect(&adding("checking"));
    shown(app);
    let later = app.drain();
    assert!(
        !later.iter().any(|line| line.contains(&adding("checking"))),
        "a key that was held said yes to the second certificate"
    );
    std::thread::sleep(READ);
    app.press(&[keysym::RETURN]);
    app.expect(&adding("checking"));
}

/// With the keyboard on a drop-down: takes the choice so many before its last.
fn choose_before_the_last(app: &mut App, before: usize) {
    app.press(&[keysym::RETURN]);
    app.press(&[keysym::END]);
    for _ in 0..before {
        app.press(&[keysym::UP]);
    }
    app.press(&[keysym::RETURN]);
}

/// The names of the folders the user named, in the order of `ConfirmedFolders::ROLES`.
fn named(desk: &Desk) -> Vec<String> {
    let mail = desk.folder.join("data").join("my-mail");
    desk.runtime.block_on(async move {
        let store = Store::open(mail).await.unwrap();
        let account = store.accounts().await.unwrap()[0].id;
        let named = store.confirmed_folders(account).await.unwrap();
        let folders = store.folders(account).await.unwrap();
        store.close().await.unwrap();
        let of = |role| {
            let id = named.folder(role)?;
            let found = folders.iter().find(|folder| folder.server_id == *id)?;
            Some(found.name.as_str().to_owned())
        };
        ConfirmedFolders::ROLES.into_iter().filter_map(of).collect()
    })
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

/// The account's name, and what is noted about the copy in Sent.
fn account_now(desk: &Desk) -> (String, SentCopies) {
    let mail = desk.folder.join("data").join("my-mail");
    desk.runtime.block_on(async move {
        let store = Store::open(mail).await.unwrap();
        let account = store.accounts().await.unwrap().remove(0);
        let copies = store.sent_copies(account.id).await.unwrap();
        store.close().await.unwrap();
        (account.display_name.as_str().to_owned(), copies)
    })
}

/// The account's own page (DESIGN §3.35): its name, the copy in Sent, and the folders that nobody looked at.
#[test]
fn the_page_of_a_mail_server_changes_the_account() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let servers = servers(&desk);
    let mut app = desk.app();
    enter_servers(&mut app, &servers, PASSWORD);
    app.press(&[keysym::RETURN]);
    trust_both(&mut app);
    app.expect_each(&[
        "the account's card is over with_account=true",
        "focus moved item=roleFolder0 ",
    ]);
    // Closed without an answer: the page asks for one.
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    app.press(&[keysym::CONTROL, u32::from(b',')]);
    app.focus("settingsNavigation");
    app.press(&[keysym::HOME]);
    tab_to(&mut app, "accountList");
    app.press(&[keysym::RETURN]);
    app.focus("menuSignInAgain");
    app.press(&[keysym::DOWN]);
    app.focus("menuSettings");
    app.press(&[keysym::RETURN]);
    app.focus("settingsBack");
    tab_to(&mut app, "noticeButton");
    let (_, before) = account_now(&desk);
    assert_eq!(before, SentCopies::default(), "nothing was sent yet");
    tab_to(&mut app, "fieldInput");
    replace(&mut app, "club");
    app.press(&[keysym::RETURN]);
    desk.wait_until("the name is kept", |desk| account_now(desk).0 == "club");
    tab_to(&mut app, "check-sent-copy");
    app.press(&[keysym::SPACE]);
    desk.wait_until("the choice is kept", |desk| {
        account_now(desk).1.chosen.is_some()
    });
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    app.quit();
    assert_eq!(servers.imap.state().violations, [] as [String; 0]);
}

#[test]
fn an_account_at_a_mail_server_is_added_by_hand() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let servers = servers(&desk);
    let mut app = desk.app();
    enter_servers(&mut app, &servers, "wrong");
    // Return in a field adds the account.
    app.press(&[keysym::RETURN]);
    trust_both(&mut app);
    app.expect(&adding("wrong-password"));
    assert_eq!(
        desk.rows(),
        [],
        "nothing is kept before both have let it in"
    );
    // The password was typed among the servers, so it is changed there, and the field has the focus.
    app.focus("button-try-again");
    app.press(&[keysym::RETURN]);
    app.expect(&adding("by-hand"));
    app.focus("fieldInput");
    replace(&mut app, PASSWORD);
    app.press(&[keysym::RETURN]);
    app.expect("accounts shown count=1");
    // Its mail is there, and the server names no folder for sent mail and none for junk: "Which folder is which?" asks.
    app.expect_each(&[
        "the account's card is over with_account=true",
        "list shown state=\"rows\" rows=3",
        "focus moved item=roleFolder0 ",
    ]);
    let told = servers.told.lock().unwrap().clone();
    assert!(told.iter().any(|verb| verb == "AUTH"), "{told:?}");
    assert!(
        !told.iter().any(|verb| verb == "MAIL"),
        "nothing was sent: {told:?}"
    );

    // "Letters" and "Scrap" are the last before "Make a new one: Sent". For junk a new one is made.
    choose_before_the_last(&mut app, 2);
    for role in 1..4 {
        next(&mut app, &format!("roleFolder{role}"));
    }
    choose_before_the_last(&mut app, 0);
    next(&mut app, "roleFolder4");
    next(&mut app, "looksRight");
    app.press(&[keysym::RETURN]);
    app.focus("messageList");
    desk.wait_until("the folders are named", |desk| {
        named(desk) == ["Letters", "Drafts", "Trash", "Junk", "Archive"]
    });
    desk.wait_until("the server has the new one", |_| {
        servers.imap.state().folders.contains_key("Junk")
    });
    assert_eq!(
        named(&desk),
        ["Letters", "Drafts", "Trash", "Junk", "Archive"],
        "it is the same one there"
    );
    assert_eq!(desk.rows(), [("ann@fastmail.com".to_owned(), false)]);
    app.drain();
    let broken: Vec<_> = app
        .seen
        .iter()
        .filter(|line| line.contains("Error: "))
        .collect();
    assert!(broken.is_empty(), "the interface broke: {broken:#?}");
    app.quit();

    // It is there again at the next start, with the password from the keyring.
    let before = servers.imap.state().sign_ins;
    let mut app = desk.app();
    app.expect("accounts shown count=1");
    app.expect("rows=3");
    desk.wait_until("it signs in again", |_| {
        servers.imap.state().sign_ins > before
    });
    app.quit();
    assert_eq!(servers.imap.state().violations, [] as [String; 0]);
}
