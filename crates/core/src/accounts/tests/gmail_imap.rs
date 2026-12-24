//! Gmail over IMAP, as an app password reaches it: kept in sync at a server that has Gmail's folders, its ids and its labels.
//! The card that asks for the app password is in [`super::google`].

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use my_mail_model::FolderRole;
use tokio::io::{
    AsyncBufReadExt as _, AsyncRead, AsyncWrite, AsyncWriteExt as _, BufReader, duplex, split,
};
use tokio::net::TcpListener;

use super::adding::{World, typed};
use super::google::{TYPED, how};
use super::imap_server::{Fake, Folder, PASSWORD, USER, mail};
use super::support::PATIENCE;
use super::syncing::{Hub, at, until_inbox_has};
use crate::accounts::{AddingCommand, AddingState};

/// What Gmail announces, without what my-mail has no use for.
const GMAIL: &str = "IMAP4rev1 UNSELECT IDLE NAMESPACE SASL-IR AUTH=PLAIN X-GM-EXT-1 UIDPLUS ENABLE MOVE CONDSTORE ESEARCH \
                     LIST-EXTENDED LIST-STATUS LITERAL- SPECIAL-USE";
const APP_PASSWORD: &str = "abcdefghijklmnop";

/// Gmail's side of the server on this computer, which knows neither this address nor Gmail's own data: the sign-in is checked
/// and handed on under its own name, and every message gets its ids and labels.
#[derive(Clone)]
struct Gmail {
    fake: Fake,
    /// How often its own data was asked for.
    asked: Arc<AtomicUsize>,
}

impl Gmail {
    fn new() -> Self {
        let fake = Fake::new(GMAIL);
        let folders = [
            ("INBOX", ""),
            ("Family", ""),
            ("[Gmail]", "\\Noselect"),
            ("[Gmail]/All Mail", "\\All"),
            ("[Gmail]/Drafts", "\\Drafts"),
            ("[Gmail]/Sent Mail", "\\Sent"),
            ("[Gmail]/Spam", "\\Junk"),
            ("[Gmail]/Starred", "\\Flagged"),
            ("[Gmail]/Trash", "\\Trash"),
        ];
        fake.state().folders = folders
            .map(|(name, attributes)| (name.to_owned(), Folder::new(attributes)))
            .into();
        Self {
            fake,
            asked: Arc::default(),
        }
    }

    /// At Gmail everything in a folder lies in "All Mail" too.
    fn deliver(&self, id: u32) {
        for folder in ["INBOX", "[Gmail]/All Mail"] {
            self.fake.folder(folder, |folder| folder.add(&mail(id)));
        }
    }

    /// Puts it behind TLS on a port of this computer.
    async fn put_up(&self, world: &World) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let acceptor = world.internet.root.server(&["localhost"]);
        let gmail = self.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (acceptor, gmail) = (acceptor.clone(), gmail.clone());
                tokio::spawn(async move {
                    if let Ok(stream) = acceptor.accept(stream).await {
                        gmail.serve(stream).await;
                    }
                });
            }
        });
        port
    }

    async fn serve(self, stream: impl AsyncRead + AsyncWrite + Send + 'static) {
        let (near, far) = duplex(1 << 16);
        let served = tokio::spawn(self.fake.clone().serve(far));
        let (from_client, to_client) = split(stream);
        let (from_server, to_server) = split(near);
        tokio::select! {
            () = each_line(from_client, to_server, |line| self.said_by_client(line)) => {}
            () = each_line(from_server, to_client, with_gmails_data) => {}
        }
        // The one who hung up is gone for the server too.
        served.await.unwrap();
    }

    fn said_by_client(&self, line: Vec<u8>) -> Vec<u8> {
        let text = String::from_utf8_lossy(&line);
        if text.contains("X-GM-MSGID") && text.contains("X-GM-LABELS") {
            self.asked.fetch_add(1, Ordering::Relaxed);
        }
        let Some((before, words)) = text.trim_end().split_once("AUTHENTICATE PLAIN ") else {
            return line;
        };
        let given = STANDARD.decode(words).unwrap();
        let is_right = given == format!("\0{TYPED}\0{APP_PASSWORD}").into_bytes();
        let password = if is_right { PASSWORD } else { "wrong" };
        let words = STANDARD.encode(format!("\0{USER}\0{password}"));
        format!("{before}AUTHENTICATE PLAIN {words}\r\n").into_bytes()
    }
}

pub(super) async fn each_line(
    from: impl AsyncRead,
    to: impl AsyncWrite,
    change: impl Fn(Vec<u8>) -> Vec<u8>,
) {
    let (from, to) = (std::pin::pin!(from), std::pin::pin!(to));
    let (mut from, mut to) = (BufReader::new(from), to);
    loop {
        let mut line = Vec::new();
        if !matches!(from.read_until(b'\n', &mut line).await, Ok(1..)) {
            return;
        }
        if to.write_all(&change(line)).await.is_err() || to.flush().await.is_err() {
            return;
        }
    }
}

/// `* 1 FETCH (UID 7 …` with Gmail's three items after the number.
fn with_gmails_data(line: Vec<u8>) -> Vec<u8> {
    let text = String::from_utf8_lossy(&line);
    let Some((before, rest)) = text.split_once(" FETCH (UID ") else {
        return line;
    };
    let end = rest.find([' ', ')']).unwrap();
    let (uid, after) = rest.split_at(end);
    if !before.starts_with("* ") {
        return line;
    }
    let id = 1_278_455_344_230_334_000 + uid.parse::<u64>().unwrap();
    format!(
        "{before} FETCH (UID {uid} X-GM-MSGID {id} X-GM-THRID {id} X-GM-LABELS (\\Inbox \"Family\"){after}"
    )
    .into_bytes()
}

#[tokio::test]
async fn gmail_with_an_app_password_gets_its_mail() {
    let mut world = World::new().await;
    let gmail = Gmail::new();
    for id in 1..=3 {
        gmail.deliver(id);
    }
    let port = gmail.put_up(&world).await;
    let mut hub = Hub::over(&world);

    // The engine goes to a server by its name, and no name of Google's leads here: so its servers are typed, on the way that
    // the card has for it. What makes it Gmail for the engine is what the server says of itself.
    how(&mut world).await;
    world.press(AddingCommand::EnterServers);
    assert!(matches!(world.state().await, AddingState::ByHand { .. }));
    let mut servers = at(port);
    servers.incoming.user = TYPED.to_owned();
    servers.password = typed(APP_PASSWORD);
    servers.outgoing_password = Some(typed(PASSWORD));
    world.press(AddingCommand::UseServers(Box::new(servers)));
    let (account, asks_folders) = world.added().await;
    assert!(!asks_folders, "Gmail says which folder is which");
    hub.up_to_date(account.id).await;
    until_inbox_has(&world, account.id, 3).await;
    assert!(gmail.asked.load(Ordering::Relaxed) > 0);

    // Its folders have their roles, and what is put away goes to "All Mail".
    let store = world.bench.records.store.clone();
    let folders = store.folders(account.id).await.unwrap();
    let named = |role| {
        let folder = folders.iter().find(|folder| folder.role == role);
        folder.map(|folder| folder.name.as_str().to_owned())
    };
    for (role, name) in [
        (FolderRole::Archive, "All Mail"),
        (FolderRole::SentItems, "Sent Mail"),
        (FolderRole::Drafts, "Drafts"),
        (FolderRole::JunkEmail, "Spam"),
        (FolderRole::DeletedItems, "Trash"),
        (FolderRole::Regular, "Family"),
    ] {
        assert_eq!(named(role).as_deref(), Some(name));
    }
    let can = store.capabilities(account.id).await.unwrap();
    assert!(can.push && !can.automatic_replies && !can.calendar);

    // New mail comes by itself.
    let began = Instant::now();
    while gmail.fake.count("IDLE") == 0 {
        assert!(began.elapsed() < PATIENCE, "nobody listens");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    gmail.deliver(4);
    gmail.fake.tell("* 4 EXISTS");
    until_inbox_has(&world, account.id, 4).await;
    hub.stop().await;

    // After a restart it signs in with what the keyring kept.
    let before = gmail.fake.state().sign_ins;
    world.restart().await;
    gmail.deliver(5);
    let mut hub = Hub::over(&world);
    hub.up_to_date(account.id).await;
    until_inbox_has(&world, account.id, 5).await;
    assert!(gmail.fake.state().sign_ins > before);
    hub.stop().await;
    assert_eq!(gmail.fake.state().violations, Vec::<String>::new());
}
