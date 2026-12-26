//! An account at a mail server, added through the approved cards (DESIGN §3.32 to §3.34), end to end: the app on a desk of its own
//! ([`desk`]), with IMAP and SMTP behind real TLS on this computer. Its certificate is its own, as that of a mail program on
//! this computer is, so the card that compares it is part of the way.

// The desk is a Linux desktop of its own: D-Bus, X11 or Wayland, and a Secret Service.
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

#[path = "../../crates/imap/tests/common/mod.rs"]
mod common;
mod desk;
#[path = "mail_server/readable.rs"]
mod readable;

use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{EVERYTHING, Fake, Folder, Trick};
use desk::import::{
    bring_it_in, open_import_and_export, page_anew, page_from_the_list, stands, step, tab_to,
};
use desk::{App, Desk, keysym};
use my_mail_dav::fake::{FakeDav, Fault, Manner};
use my_mail_model::ConfirmedFolders;
use my_mail_store::{SentCopies, Store};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::crypto::aws_lc_rs;
use tokio_rustls::rustls::pki_types::PrivateKeyDer;

const PASSWORD: &str = "made-up-word";

/// What a server notes, for the test to look at.
type Noted = Arc<Mutex<Vec<String>>>;

/// The two servers, and what the one for outgoing mail was told.
struct Servers {
    imap: Fake,
    imap_port: u16,
    smtp_port: u16,
    told: Noted,
    /// The mails it was given, whole.
    sent: Noted,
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

/// What a server for outgoing mail says to one client. It notes each word it is told, and the mails it is given.
async fn take_mails(
    stream: impl AsyncRead + AsyncWrite + Unpin,
    told: &Mutex<Vec<String>>,
    sent: &Mutex<Vec<String>>,
) {
    let mut stream = BufReader::new(stream);
    let _ = stream.write_all(b"220 ready\r\n").await;
    let mut line = String::new();
    while stream.read_line(&mut line).await.is_ok_and(|read| read > 0) {
        let verb = line
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_uppercase();
        told.lock().unwrap().push(verb.clone());
        let answer = match &*verb {
            "EHLO" => "250-here\r\n250-SIZE 1000000\r\n250 AUTH PLAIN\r\n",
            "AUTH" => "235 welcome\r\n",
            "DATA" => "354 go on\r\n",
            "QUIT" => "221 bye\r\n",
            _ => "250 ok\r\n",
        };
        if stream.write_all(answer.as_bytes()).await.is_err() {
            return;
        }
        if verb == "DATA" {
            let Some(mail) = whole_mail(&mut stream).await else {
                return;
            };
            sent.lock().unwrap().push(mail);
            if stream.write_all(b"250 taken\r\n").await.is_err() {
                return;
            }
        }
        line.clear();
    }
}

/// A mail up to the line with a dot alone, without the dots that were put before others. `None` when it is cut off.
async fn whole_mail(stream: &mut (impl AsyncBufRead + Unpin)) -> Option<String> {
    let mut mail = String::new();
    let mut line = String::new();
    loop {
        line.clear();
        if stream.read_line(&mut line).await.ok()? == 0 {
            return None;
        }
        if line == ".\r\n" {
            return Some(mail);
        }
        mail += line.strip_prefix('.').unwrap_or(&line);
    }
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
    let (told, sent) = <(Noted, Noted)>::default();
    let (kept, mails) = (Arc::clone(&told), Arc::clone(&sent));
    desk.runtime.spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let acceptor = acceptor_out.clone();
            let (told, sent) = (Arc::clone(&kept), Arc::clone(&mails));
            tokio::spawn(async move {
                let Ok(stream) = acceptor.accept(stream).await else {
                    return;
                };
                take_mails(stream, &told, &sent).await;
            });
        }
    });
    Servers {
        imap,
        imap_port,
        smtp_port,
        told,
        sent,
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

/// "Which folder is which?": Letters and Scrap, the last two before "Make a new one".
fn name_the_folders(app: &mut App) {
    // "Letters" and "Scrap" are the last before "Make a new one: Sent". For junk a new one is made.
    choose_before_the_last(app, 2);
    for role in 1..4 {
        next(app, &format!("roleFolder{role}"));
    }
    choose_before_the_last(app, 0);
    next(app, "roleFolder4");
    next(app, "looksRight");
    app.press(&[keysym::RETURN]);
    app.focus("messageList");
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

    name_the_folders(&mut app);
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

fn letter(number: u32) -> String {
    format!(
        "From: Tom Becker <tom@example.com>\r\nTo: ann@example.org\r\nSubject: Letter {number}\r\n\
         Date: Mon, {number:02} Mar 2014 10:00:00 +0000\r\nMessage-ID: <{number}@example.com>\r\n\r\nLine {number}\r\n"
    )
}

/// How many messages are in the server's folders whose name has these words.
fn brought(servers: &Servers, words: &str) -> usize {
    let state = servers.imap.state();
    let folders = state
        .folders
        .iter()
        .filter(|(name, _)| name.contains(words));
    folders.map(|(_, folder)| folder.mails.len()).sum()
}

const CALENDAR: &str = "\
BEGIN:VCALENDAR
VERSION:2.0
PRODID:-//example.com//Rowing//EN
X-WR-CALNAME:Rowing
BEGIN:VEVENT
UID:1@example.com
DTSTAMP:20140303T100000Z
DTSTART:20140310T170000Z
DTEND:20140310T180000Z
SUMMARY:Training
END:VEVENT
END:VCALENDAR
";

/// A calendar stands below the folders, with a check of its own. This account has a mail server only, so it is not brought in.
fn look_at_a_calendar(desk: &Desk, app: &mut App) {
    let ics = desk.folder.join("rowing.ics");
    std::fs::write(&ics, CALENDAR.replace('\n', "\r\n")).unwrap();
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    open_import_and_export(app);
    tab_to(app, "chooseFiles");
    desk.choices.lock().unwrap().push(ics);
    app.press(&[keysym::RETURN]);
    app.expect(&step("what"));
    app.focus("filesFolder0");
    desk.picture("calendar");
    tab_to(app, "files-continue");
    app.press(&[keysym::RETURN]);
    app.expect(&step("where"));
    app.focus("filesAccount");
    desk.picture("calendar-where");
    app.press(&[keysym::ESCAPE]);
    app.expect(&step(""));
}

/// Old mail (DESIGN §3.43): a small mbox comes in, is paused, goes on after a restart; a folder of single messages; and what came in
/// is taken out again.
#[test]
fn old_mail_is_brought_in_and_taken_out_again() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let old = desk.folder.join("old-mail.mbox");
    let mbox: Vec<String> = (1..=4)
        .map(|number| {
            format!(
                "From tom@example.com Mon Mar  3 10:00:00 2014\n{}\n",
                letter(number).replace("\r\n", "\n")
            )
        })
        .collect();
    std::fs::write(&old, mbox.concat()).unwrap();
    let singles = desk.folder.join("singles");
    std::fs::create_dir(&singles).unwrap();
    for number in 5..=6 {
        std::fs::write(singles.join(format!("{number}.eml")), letter(number)).unwrap();
    }

    let servers = servers(&desk);
    let mut app = desk.app();
    enter_servers(&mut app, &servers, PASSWORD);
    app.press(&[keysym::RETURN]);
    trust_both(&mut app);
    app.expect("focus moved item=roleFolder0 ");
    name_the_folders(&mut app);

    open_import_and_export(&mut app);
    tab_to(&mut app, "chooseFiles");
    desk.picture("page");
    desk.choices.lock().unwrap().push(old.clone());
    // The server takes its time over the second message: long enough to press Pause.
    servers.imap.trick("APPEND", Trick::Late(Duration::ZERO));
    servers
        .imap
        .trick("APPEND", Trick::Late(Duration::from_secs(6)));
    app.press(&[keysym::RETURN]);
    bring_it_in(&mut app);
    app.expect(&stands(1, "Running"));
    tab_to(&mut app, "filesAct-pause");
    desk.picture("running");
    app.press(&[keysym::RETURN]);
    app.expect(&stands(1, "Paused"));
    // The second one stands with the server, which takes it in after its time.
    desk.wait_until("what was on its way has come in", |_| {
        brought(&servers, "Imported from") >= 2
    });
    let so_far = brought(&servers, "Imported from");
    assert!(so_far < 4, "{so_far} came in before Pause");
    app.assert_no_problems();
    app.quit();

    // Quitting loses nothing, and it stays paused until the user says otherwise.
    let mut app = desk.app();
    app.expect(&stands(1, "Paused"));
    app.focus("messageList");
    open_import_and_export(&mut app);
    tab_to(&mut app, "filesAct-go-on");
    app.press(&[keysym::RETURN]);
    app.expect(&stands(1, "Done"));
    assert_eq!(brought(&servers, "Imported from"), 4);
    assert_eq!(
        std::fs::read_to_string(&old).unwrap(),
        mbox.concat(),
        "the file is only read"
    );

    // A folder of single messages.
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    open_import_and_export(&mut app);
    tab_to(&mut app, "chooseFolder");
    desk.choices.lock().unwrap().push(singles);
    app.press(&[keysym::RETURN]);
    bring_it_in(&mut app);
    app.expect(&stands(2, "Done"));
    assert_eq!(brought(&servers, "Imported from"), 6);

    look_at_a_calendar(&desk, &mut app);

    // The first is taken out again: its row is the last, the newest stand first.
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    open_import_and_export(&mut app);
    tab_to(&mut app, "chooseFolder");
    tab_to(&mut app, "filesAct-show");
    tab_to(&mut app, "filesAct-show");
    app.press(&[keysym::RETURN]);
    app.expect(&step("result"));
    app.focus("files-open-folder");
    desk.picture("result");
    tab_to(&mut app, "filesNoteAct");
    app.press(&[keysym::RETURN]);
    // Keeping them has the keyboard: nothing brings them back.
    app.focus("confirmCancel");
    desk.picture("question");
    tab_to(&mut app, "confirmAct");
    app.press(&[keysym::RETURN]);
    app.expect(&stands(1, "Removed"));
    assert_eq!(
        brought(&servers, "Imported from"),
        2,
        "the other import stays"
    );
    app.assert_no_problems();
    app.assert_log_keeps_secrets();
    app.quit();
    assert_eq!(servers.imap.state().violations, [] as [String; 0]);
}

/// The network of a server of calendars and contacts, which knows the mail's password: the app is told where it is.
fn dav_beside(desk: &mut Desk) -> FakeDav {
    let dav = desk.runtime.block_on(FakeDav::start(Manner {
        // It writes to the guests of a meeting by itself.
        schedules: true,
        ..Manner::default()
    }));
    dav.set_password(PASSWORD);
    let network = dav.network();
    let root = desk.folder.join("dav.der");
    std::fs::write(&root, &network.root).unwrap();
    let ports: Vec<String> = network
        .ports
        .iter()
        .map(|(of, stands)| format!("{of}:{stands}"))
        .collect();
    desk.servers.push((
        my_mail::TEST_DAV_VAR,
        format!("{} {} {}", network.dns, ports.join(","), root.display()),
    ));
    dav
}

/// Names the server on the account's page: for the calendar, and the contacts are on the same one.
fn use_dav(desk: &Desk, app: &mut App, dav: &FakeDav) {
    app.press(&[keysym::CONTROL, u32::from(b',')]);
    app.focus("settingsNavigation");
    app.press(&[keysym::HOME]);
    tab_to(app, "accountList");
    app.press(&[keysym::RETURN]);
    app.focus("menuSignInAgain");
    app.press(&[keysym::DOWN]);
    app.focus("menuSettings");
    app.press(&[keysym::RETURN]);
    app.focus("settingsBack");
    tab_to(app, "change-calendar");
    app.press(&[keysym::RETURN]);
    app.focus("fieldInput");
    replace(app, "dav.example.org");
    app.press(&[keysym::RETURN]);
    desk.wait_until("both are read", |_| {
        let asked = dav.requests();
        ["/calendars/", "/addressbooks/"].iter().all(|home| {
            let mut asked = asked.iter();
            asked.any(|request| request.path.starts_with(home))
        })
    });
    // The dialog is gone, and the keyboard is on the row that it was opened from.
    app.focus("change-calendar");
}

const FAMILY: [&str; 4] = ["Birthday", "Dentist", "Dinner", "School play"];

fn family() -> String {
    let event = |(number, title): (usize, &&str)| {
        let guest =
            "ORGANIZER:mailto:ann@fastmail.com\r\nATTENDEE;CN=Tom:mailto:tom@example.net\r\n";
        let guest = if *title == "Dinner" { guest } else { "" };
        format!(
            "BEGIN:VEVENT\r\nUID:{number}@example.com\r\nDTSTAMP:20250101T000000Z\r\nDTSTART:2025040{0}T100000Z\r\n\
             DTEND:2025040{0}T110000Z\r\nSUMMARY:{title}\r\n{guest}END:VEVENT\r\n",
            number + 1
        )
    };
    let events: String = FAMILY.iter().enumerate().map(event).collect();
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//t\r\n{events}END:VCALENDAR\r\n")
}

/// A Takeout with two letters, a calendar and two people, one of them in a group as well.
fn takeout(desk: &Desk) -> std::path::PathBuf {
    let folder = desk.folder.join("Takeout");
    let put = |name: &str, text: &str| {
        let path = folder.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let mail = |number| {
        let letter = letter(number);
        format!(
            "From 14829494{number}@xxx Mon Mar 03 10:12:00 +0000 2014\r\nX-Gmail-Labels: Travel,Opened\r\n{letter}\r\n"
        )
    };
    put(
        "Mail/All mail Including Spam and Trash.mbox",
        &(mail(1) + &mail(2)),
    );
    put("Calendar/Family.ics", &family());
    let card = |first: &str, last: &str| {
        format!(
            "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:{first} {last}\r\nN:{last};{first};;;\r\nEND:VCARD\r\n"
        )
    };
    let (mateo, lena) = (card("Mateo", "Ortiz"), card("Lena", "Fischer"));
    put("Contacts/All Contacts/All Contacts.vcf", &(mateo + &lena));
    put("Contacts/Rowing/Rowing.vcf", &lena);
    folder
}

/// The events in the calendar an import made: the only one beside `work`.
fn events_there(dav: &FakeDav) -> Vec<(String, String)> {
    let made = |request: &my_mail_dav::fake::Request| {
        let name = request.path.trim_end_matches('/').rsplit('/').next();
        (request.method == "MKCALENDAR").then(|| name.unwrap().to_owned())
    };
    let Some(calendar) = dav.requests().iter().find_map(made) else {
        return Vec::new();
    };
    let names = dav.names(&calendar).into_iter();
    names.map(|name| (calendar.clone(), name)).collect()
}

/// Mail, events and contacts of a Google Takeout go to a mail server with one for calendars and contacts beside it. my-mail ends while the
/// events come in and brings in the rest at its next start; then all of it is taken out again, but for an event that was changed since.
#[test]
fn a_takeout_comes_into_an_account_with_a_calendar_server() {
    let Some(mut desk) = Desk::new() else {
        return;
    };
    let dav = dav_beside(&mut desk);
    let servers = servers(&desk);
    let folder = takeout(&desk);
    let mut app = desk.app();
    enter_servers(&mut app, &servers, PASSWORD);
    app.press(&[keysym::RETURN]);
    trust_both(&mut app);
    app.expect("focus moved item=roleFolder0 ");
    name_the_folders(&mut app);
    use_dav(&desk, &mut app, &dav);

    page_anew(&mut app);
    tab_to(&mut app, "chooseFolder");
    desk.choices.lock().unwrap().push(folder);
    dav.fail("PUT", "", Fault::Late(Duration::from_secs(1)), usize::MAX);
    app.press(&[keysym::RETURN]);
    bring_it_in(&mut app);
    app.expect(&stands(1, "Running"));
    desk.wait_until("the first event is there", |_| {
        !events_there(&dav).is_empty()
    });
    app.assert_no_problems();
    app.quit();
    assert!(
        events_there(&dav).len() < FAMILY.len(),
        "all came in before the end"
    );

    dav.recover();
    let mut app = desk.app();
    // What is left comes in while the window opens.
    app.expect_each(&[&stands(1, "Done"), "focus moved item=messageList "]);
    let there = events_there(&dav);
    let text = |(calendar, name): &(String, String)| dav.text(calendar, name).unwrap();
    for title in FAMILY {
        let named = there.iter().filter(|own| text(own).contains(title));
        assert_eq!(named.count(), 1, "{title}");
    }
    assert_eq!(there.len(), FAMILY.len());
    // Two people, and the group that was made for them.
    let cards = dav.names("people").into_iter();
    let cards = cards.map(|name| dav.text("people", &name).unwrap());
    let (groups, people): (Vec<_>, Vec<_>) = cards.partition(|card| card.contains("KIND:group"));
    assert_eq!(
        (people.len(), groups.len()),
        (2, 1),
        "{people:#?} {groups:#?}"
    );
    assert_eq!(dav.told(), [] as [String; 0], "nobody was invited");
    assert_eq!(brought(&servers, "Imported from"), 2);

    // Somebody changes one of them.
    let play = there.iter().find(|own| text(own).contains("School play"));
    let play = play.unwrap();
    let later = text(play).replace("School play", "School play at seven");
    dav.put(&play.0, &play.1, later);
    page_from_the_list(&mut app);
    tab_to(&mut app, "filesAct-show");
    app.press(&[keysym::RETURN]);
    app.expect(&step("result"));
    app.focus("files-open-folder");
    desk.picture("dav-result");
    tab_to(&mut app, "filesNoteAct");
    app.press(&[keysym::RETURN]);
    app.focus("confirmCancel");
    desk.picture("dav-question");
    tab_to(&mut app, "confirmAct");
    app.press(&[keysym::RETURN]);
    app.expect(&stands(1, "Removed"));
    desk.picture("dav-removed");
    let left = events_there(&dav);
    assert_eq!(left.len(), 1);
    assert!(text(&left[0]).contains("School play at seven"));
    assert_eq!(dav.names("people"), [] as [String; 0]);
    assert_eq!(brought(&servers, "Imported from"), 0);
    app.assert_no_problems();
    app.assert_log_keeps_secrets();
    app.quit();
    assert_eq!(servers.imap.state().violations, [] as [String; 0]);
}
