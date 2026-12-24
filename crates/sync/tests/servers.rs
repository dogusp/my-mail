//! The engine and all reading against a real mail server on this computer. Not run by default; `tests/servers.sh` starts one after
//! another. Every test has a mailbox of its own there.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;
#[path = "../../imap/tests/common/real.rs"]
mod real;

use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use common::PATIENCE;
use my_mail_imap::{
    Connection, Feature, Flag, FolderRef, ImapClient, ImapServer, MailboxName, MessageRecord,
    NewMessage, Pipes, Security, Uid, UidSet, UidValidity,
};
use my_mail_model::{
    AccountId, Capabilities, Folder, FolderRole, ListScope, MailAction, MessageSummary, ServerId,
};
use my_mail_net::TlsClient;
use my_mail_provider::imap::{AnyCredentials, ImapMailbox, Kept, OldDraft, OwnCopy, OwnMessage};
use my_mail_provider::{Client, DownloadError, ErrorKind, Found, Search};
use my_mail_search::{Calendar, Places, Query};
use my_mail_store::{Chosen, Store};
use my_mail_sync::{Activity, BegunMoves, Connectivity, Engine, Notice, Parts};
use real::Fixed;
use tokio::io::{AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _, DuplexStream};
use tokio::sync::{mpsc, watch};

/// The token source of the clients that have one; a mail server has none.
type Nobody = Arc<common::fake::FakeTokens>;

const INBOX: &str = "INBOX";
const ARCHIVE: &str = "Archive";
const TRASH: &str = "Trash";

fn named(name: &str) -> MailboxName {
    MailboxName::new(name).unwrap()
}

fn letter(number: u32) -> Vec<u8> {
    format!(
        "Message-ID: <{number}@example.org>\r\nFrom: Bo <bo@example.org>\r\nTo: Ada <ada@example.org>\r\n\
         Date: Sun, 1 Mar 2026 10:{:02}:00 +0000\r\nSubject: Number {number}\r\n\r\nHello number {number}\r\n",
        number % 60
    )
    .into_bytes()
}

/// Another program at the same mailbox.
struct Other(Connection);

impl Other {
    async fn add(&mut self, folder: &str, raw: &[u8], flags: &[Flag]) {
        let new = NewMessage {
            source: &mut &*raw,
            size: raw.len() as u64,
            flags,
            // Two copies are the same in this too.
            date: Some(my_mail_model::Timestamp::from_unix_millis(
                1_772_359_200_000,
            )),
        };
        self.0.append(&named(folder), new).await.unwrap();
    }

    async fn validity(&mut self, folder: &str) -> UidValidity {
        self.0.open(&named(folder)).await.unwrap().validity
    }

    /// What is in a folder, without what is only waiting to be removed.
    async fn all(&mut self, folder: &str) -> Vec<MessageRecord> {
        let validity = self.validity(folder).await;
        let name = named(folder);
        let at = FolderRef {
            name: &name,
            validity,
        };
        let uids = self.0.list_uids(at).await.unwrap();
        let mut found = if uids.is_empty() {
            Vec::new()
        } else {
            self.0.messages(at, &uids).await.unwrap().found
        };
        found.retain(|record| !record.flags.deleted);
        found.sort_by_key(|record| record.uid);
        found
    }

    async fn count(&mut self, folder: &str) -> usize {
        self.all(folder).await.len()
    }

    /// The number of the message with this subject.
    async fn uid(&mut self, folder: &str, number: u32) -> Uid {
        let wanted = format!("<{number}@example.org>");
        let all = self.all(folder).await;
        let one = all
            .iter()
            .find(|record| String::from_utf8_lossy(&record.header.0).contains(&wanted));
        one.unwrap().uid
    }

    async fn flag(&mut self, folder: &str, number: u32, flag: Flag, on: bool) {
        let one = UidSet::from(self.uid(folder, number).await);
        let validity = self.validity(folder).await;
        let name = named(folder);
        let at = FolderRef {
            name: &name,
            validity,
        };
        let acted = self.0.change_flags(at, &one, &[flag], on).await.unwrap();
        assert_eq!(acted.done, one);
    }

    async fn relocate(&mut self, from: &str, number: u32, to: &str) {
        let one = UidSet::from(self.uid(from, number).await);
        let validity = self.validity(from).await;
        let name = named(from);
        let at = FolderRef {
            name: &name,
            validity,
        };
        let moved = self.0.move_messages(at, &one, &named(to)).await.unwrap();
        assert_eq!(moved.done.len(), 1);
    }

    /// Takes a message away, as far as the server can.
    async fn remove(&mut self, folder: &str, number: u32) {
        let one = UidSet::from(self.uid(folder, number).await);
        let validity = self.validity(folder).await;
        let name = named(folder);
        let at = FolderRef {
            name: &name,
            validity,
        };
        let acted = self.0.finish_move(at, &one).await.unwrap();
        assert_eq!(acted.done, one);
    }

    /// The same mail in a folder that was made anew: other numbers for everything.
    async fn number_anew(&mut self, folder: &str, mails: &[Vec<u8>]) {
        let before = self.validity(folder).await;
        let name = named(folder);
        self.0.delete_folder(&name).await.unwrap();
        // The generation of a folder is the second it was made in at some servers.
        tokio::time::sleep(Duration::from_millis(1_100)).await;
        self.0.create_folder(&name, None).await.unwrap();
        for raw in mails {
            self.add(folder, raw, &[]).await;
        }
        assert_ne!(self.validity(folder).await, before);
    }
}

struct Bench {
    other: Other,
    mailbox: Client<Nobody>,
    store: Store,
    account: AccountId,
    dir: tempfile::TempDir,
    engine: Option<Engine>,
    network: watch::Sender<Connectivity>,
    sender: mpsc::UnboundedSender<(AccountId, Notice)>,
    notices: mpsc::UnboundedReceiver<(AccountId, Notice)>,
    user: String,
    /// What my-mail's connections go through, if they do.
    line: Option<Line>,
}

/// A new start of my-mail: nothing is in memory.
async fn client(user: &str) -> ImapMailbox {
    let (server, tls) = real::server().await;
    let credentials = AnyCredentials::new(Fixed::of(user));
    ImapMailbox::new(
        ImapClient::new(server, tls, credentials, None),
        Capabilities::IMAP,
    )
}

impl Bench {
    /// `name` is that of the test, and of the mailbox.
    async fn new(name: &str) -> Self {
        let user = format!("{name}@example.org");
        let (server, tls) = real::server().await;
        let greeted = my_mail_imap::Greeted::connect(&server, &tls).await.unwrap();
        let credential = my_mail_imap::Credentials::credential(&Fixed::of(&user))
            .await
            .unwrap();
        let mut other = Other(greeted.sign_in(&credential).await.unwrap());
        let there = other.0.folders().await.unwrap();
        for name in [ARCHIVE, TRASH, "Sent", "Drafts"] {
            if !there.iter().any(|folder| folder.name == named(name)) {
                other.0.create_folder(&named(name), None).await.unwrap();
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        let account = common::account(&store, 1).await;
        let (sender, notices) = mpsc::unbounded_channel();
        Self {
            other,
            mailbox: client(&user).await.into(),
            store,
            account,
            dir,
            engine: None,
            network: watch::Sender::new(Connectivity::Unknown),
            sender,
            notices,
            user,
            line: None,
        }
    }

    /// Starts my-mail anew, with what is in the store.
    async fn start(&mut self) {
        let (mut server, tls) = real::server().await;
        if let Some(line) = &self.line {
            server = line.to(server, &tls);
        }
        let credentials = AnyCredentials::new(Fixed::of(&self.user));
        let client = ImapClient::new(server, tls, credentials, None);
        let begun = BegunMoves::new(self.store.clone(), self.account);
        let mailbox = ImapMailbox::new(client, Capabilities::IMAP);
        self.mailbox = mailbox.with_move_log(begun).into();
        self.engine = Some(Engine::start(Parts {
            account: self.account,
            mailbox: self.mailbox.clone(),
            store: self.store.clone(),
            network: self.network.subscribe(),
            notices: self.sender.clone(),
            opened: None,
            // The regular looks are an hour apart.
            config: common::on_demand(),
        }));
        self.up_to_date().await;
    }

    async fn stop(&mut self) {
        self.engine.take().unwrap().stop().await;
        while self.notices.try_recv().is_ok() {}
    }

    fn engine(&self) -> &Engine {
        self.engine.as_ref().unwrap()
    }

    async fn up_to_date(&mut self) {
        loop {
            let notice = tokio::time::timeout(PATIENCE, self.notices.recv()).await;
            if let Notice::Status(status) = notice.expect("a notice in time").unwrap().1
                && status.activity == Activity::UpToDate
            {
                return;
            }
        }
    }

    async fn folder(&self, name: &str) -> Folder {
        let folders = self.store.folders(self.account).await.unwrap();
        folders
            .into_iter()
            .find(|folder| match name {
                INBOX => folder.role == FolderRole::Inbox,
                name => folder.name.as_str() == name,
            })
            .unwrap_or_else(|| panic!("no {name}"))
    }

    async fn messages(&self, folder: &str) -> Vec<MessageSummary> {
        common::messages(&self.store, self.folder(folder).await.id).await
    }

    async fn message(&self, folder: &str, number: u32) -> MessageSummary {
        let subject = format!("Number {number}");
        let all = self.messages(folder).await;
        let one = all.iter().find(|one| one.subject.as_str() == subject);
        one.unwrap_or_else(|| panic!("no {subject} in {all:?}"))
            .clone()
    }

    /// Waits until a folder here holds what `wanted` says.
    async fn until(&self, folder: &str, wanted: impl Fn(&[MessageSummary]) -> bool) {
        let began = Instant::now();
        loop {
            let messages = self.messages(folder).await;
            if wanted(&messages) {
                return;
            }
            assert!(began.elapsed() < PATIENCE, "it stays at {messages:?}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn act(&self, message: &MessageSummary, action: MailAction) {
        let chosen = Chosen::Messages(vec![message.id]);
        self.store.act(chosen, action).await.unwrap();
    }

    /// Waits until the server has everything, or until it was given up.
    async fn sent(&self) {
        let began = Instant::now();
        while self.store.waiting_steps().await.unwrap() > 0 {
            assert!(began.elapsed() < PATIENCE, "it still waits");
            // What was put off for some minutes is due.
            let database = rusqlite::Connection::open(self.dir.path().join("mail.db")).unwrap();
            database.busy_timeout(PATIENCE).unwrap();
            let due =
                "UPDATE message_shadows SET retry_at = 0 * retry_at, held_until = 0 * held_until";
            database.execute(due, []).unwrap();
            self.engine().changed();
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn failures(&self) -> usize {
        self.store.take_failures().await.unwrap().len()
    }
}

#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers.sh"]
async fn what_happens_there_is_seen_here() {
    let mut bench = Bench::new("news").await;
    for number in 1..=3 {
        bench.other.add(INBOX, &letter(number), &[]).await;
    }
    bench.start().await;
    assert_eq!(bench.messages(INBOX).await.len(), 3);
    // By the server's own word: the next regular look is an hour away.
    bench.other.add(INBOX, &letter(4), &[Flag::Seen]).await;
    bench.until(INBOX, |messages| messages.len() == 4).await;
    assert!(bench.message(INBOX, 4).await.read);
    bench.other.remove(INBOX, 1).await;
    bench.until(INBOX, |messages| messages.len() == 3).await;
    // Another program changed the folder's numbers, its flags and its content while my-mail was not there.
    bench.stop().await;
    let before = bench.message(INBOX, 2).await;
    bench.other.flag(INBOX, 2, Flag::Seen, true).await;
    bench.other.flag(INBOX, 2, Flag::Flagged, true).await;
    bench.other.flag(INBOX, 4, Flag::Seen, false).await;
    bench.other.relocate(INBOX, 3, ARCHIVE).await;
    bench.start().await;
    let after = bench.message(INBOX, 2).await;
    assert_eq!((after.id, after.read), (before.id, true));
    assert_ne!(after.flag, before.flag);
    assert!(!bench.message(INBOX, 4).await.read);
    assert_eq!(bench.messages(INBOX).await.len(), 2);
    assert_eq!(bench.messages(ARCHIVE).await.len(), 1);
    // The network was away.
    bench.network.send_replace(Connectivity::Offline);
    bench.network.send_replace(Connectivity::Online);
    bench.other.add(INBOX, &letter(5), &[]).await;
    bench.until(INBOX, |messages| messages.len() == 3).await;
    bench.stop().await;
}

#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers.sh"]
async fn what_the_user_does_is_there() {
    let mut bench = Bench::new("acts").await;
    for number in 1..=4 {
        bench.other.add(INBOX, &letter(number), &[]).await;
    }
    bench.start().await;
    let archive = bench.folder(ARCHIVE).await.id;
    let [one, two, three] = [
        bench.message(INBOX, 1).await,
        bench.message(INBOX, 2).await,
        bench.message(INBOX, 3).await,
    ];
    bench.act(&one, MailAction::Read(true)).await;
    bench.act(&two, MailAction::Read(true)).await;
    bench.act(&two, MailAction::MoveTo(archive)).await;
    bench.act(&three, MailAction::Delete).await;
    bench.sent().await;
    assert_eq!(bench.other.count(INBOX).await, 2);
    assert!(bench.other.all(INBOX).await[0].flags.seen);
    let there = bench.other.all(ARCHIVE).await;
    assert_eq!((there.len(), there[0].flags.seen), (1, true));
    assert_eq!(bench.other.count(TRASH).await, 1);
    let here = bench.message(ARCHIVE, 2).await;
    assert_eq!((here.id, here.read), (two.id, true));
    // Its new number is right: it is what leads back.
    let inbox = bench.folder(INBOX).await.id;
    bench.act(&here, MailAction::MoveTo(inbox)).await;
    bench.sent().await;
    assert_eq!(bench.other.count(INBOX).await, 3);
    assert_eq!(bench.other.count(ARCHIVE).await, 0);
    assert_eq!(bench.failures().await, 0);
    // What is there is what is here, after a new start too.
    bench.stop().await;
    bench.start().await;
    assert_eq!(bench.messages(INBOX).await.len(), 3);
    assert_eq!(bench.message(INBOX, 2).await.id, two.id);
    bench.stop().await;
}

/// Another program moved what the user deletes here: it is found and deleted there. With a second one just like it, neither is
/// touched, and the user hears of it.
#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers.sh"]
async fn what_was_moved_away_is_followed_or_given_up() {
    for (name, times) in [("followed", 1), ("given-up", 2)] {
        let mut bench = Bench::new(name).await;
        for number in 1..=3 {
            bench.other.add(INBOX, &letter(number), &[]).await;
        }
        bench.start().await;
        let two = bench.message(INBOX, 2).await;
        bench.stop().await;
        bench.other.relocate(INBOX, 2, ARCHIVE).await;
        for _ in 1..times {
            bench.other.add(ARCHIVE, &letter(2), &[]).await;
        }
        bench.act(&two, MailAction::Delete).await;
        bench.start().await;
        bench.sent().await;
        let counts = (
            bench.other.count(ARCHIVE).await,
            bench.other.count(TRASH).await,
        );
        if times == 1 {
            assert_eq!((counts, bench.failures().await), ((0, 1), 0));
        } else {
            assert_eq!((counts, bench.failures().await), ((2, 0), 1));
        }
        bench.stop().await;
    }
}

#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers.sh"]
async fn a_folder_made_anew_has_the_same_messages() {
    let mut bench = Bench::new("anew").await;
    let mails: Vec<Vec<u8>> = (1..=30).map(letter).collect();
    for raw in &mails {
        bench.other.add(ARCHIVE, raw, &[]).await;
    }
    bench.start().await;
    let ids = async |bench: &Bench| {
        let mut all: Vec<_> = bench
            .messages(ARCHIVE)
            .await
            .iter()
            .map(|one| (one.id, one.subject.to_string()))
            .collect();
        all.sort();
        all
    };
    let before = ids(&bench).await;
    assert_eq!(before.len(), 30);
    let old = bench.message(ARCHIVE, 7).await.server_id;
    bench.stop().await;
    bench.other.number_anew(ARCHIVE, &mails).await;
    bench.start().await;
    assert_eq!(ids(&bench).await, before);
    let new = bench.message(ARCHIVE, 7).await.server_id;
    assert_ne!(new, old);
    // The old number is no message's, and never another's.
    let error = bench.mailbox.body(&old).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::CursorExpired);
    let body = bench.mailbox.body(&new).await.unwrap().unwrap();
    assert_eq!(body.content.trim_end(), "Hello number 7");
    bench.stop().await;
}

/// A mail with its text, and its files with their names and content.
struct Odd {
    raw: Vec<u8>,
    text: &'static str,
    files: Vec<(&'static str, Vec<u8>)>,
}

/// Mails in the charsets and encodings of the world, right and wrong.
fn odd() -> Vec<Odd> {
    let one = |fields: &str, content: &[u8], text: &'static str| {
        let mut raw =
            format!("From: bo@example.org\nSubject: Odd\nMIME-Version: 1.0\n{fields}\n\n")
                .replace('\n', "\r\n")
                .into_bytes();
        raw.extend_from_slice(content);
        raw.extend_from_slice(b"\r\n");
        Odd {
            raw,
            text,
            files: Vec::new(),
        }
    };
    let coded = |charset: &str, encoding: &str, content: &[u8], text| {
        let fields = format!(
            "Content-Type: text/plain; charset={charset}\nContent-Transfer-Encoding: {encoding}"
        );
        one(&fields, content, text)
    };
    let mut all = vec![
        coded(
            "windows-1254",
            "8bit",
            b"\xdei\xfeli, g\xfcne\xfe",
            "\u{15e}i\u{15f}li, g\u{fc}ne\u{15f}",
        ),
        coded(
            "iso-2022-jp",
            "7bit",
            b"\x1b$B$3$s$K$A$O\x1b(B",
            "\u{3053}\u{3093}\u{306b}\u{3061}\u{306f}",
        ),
        coded(
            "koi8-r",
            "base64",
            b"8NLJ\r\n18XU",
            "\u{41f}\u{440}\u{438}\u{432}\u{435}\u{442}",
        ),
        coded("gb18030", "8bit", b"\xc4\xe3\xba\xc3", "\u{4f60}\u{597d}"),
        coded("utf-16", "base64", b"//5IAGkA", "Hi"),
        coded("x-nobody-knows", "x-neither", b"plain", "plain"),
        coded("utf-8", "BASE64", b"Y2Fm\r\n w6k= \r\n", "caf\u{e9}"),
        coded(
            "utf-8",
            "quoted-printable",
            b"caf=c3=\r\n=A9 =zz",
            "caf\u{e9} =zz",
        ),
        // No word on what it is, and it is no ASCII.
        one("X-Nothing: said", b"caf\xc3\xa9", "caf\u{e9}"),
    ];
    let mut files = one(
        "Content-Type: multipart/mixed; boundary=\"b\"",
        b"--b\r\nContent-Type: text/plain\r\n\r\nFiles\r\n--b\r\n\
          Content-Type: application/octet-stream\r\nContent-Transfer-Encoding: x-uuencode\r\n\
          Content-Disposition: attachment; filename=\"cat.txt\"\r\n\r\nbegin 644 cat.txt\r\n#8V%T\r\n`\r\nend\r\n--b\r\n\
          Content-Type: application/octet-stream\r\nContent-Transfer-Encoding: 8bit\r\n\
          Content-Disposition: attachment;\r\n filename*0*=iso-8859-9''g%FCn;\r\n filename*1=\".bin\"\r\n\r\n\
          \x80\xff\xfe\r\nend\r\n--b\r\n\
          Content-Type: application/pdf; name=\"=?utf-8?B?w7YucGRm?=\"\r\nContent-Transfer-Encoding: base64\r\n\r\n\r\n--b--",
        "Files",
    );
    files.files = vec![
        ("cat.txt", b"cat".to_vec()),
        ("g\u{fc}n.bin", b"\x80\xff\xfe\r\nend".to_vec()),
        ("\u{f6}.pdf", Vec::new()),
    ];
    all.push(files);
    all
}

#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers.sh"]
async fn every_charset_and_encoding_is_read() {
    let mut bench = Bench::new("odd").await;
    let odd = odd();
    for one in &odd {
        bench.other.add(INBOX, &one.raw, &[]).await;
    }
    bench.start().await;
    let mut here = bench.messages(INBOX).await;
    let number =
        |id: &ServerId| -> u32 { id.as_str().rsplit('.').next().unwrap().parse().unwrap() };
    here.sort_by_key(|message| number(&message.server_id));
    assert_eq!(here.len(), odd.len());
    for (message, one) in here.iter().zip(&odd) {
        let raw = String::from_utf8_lossy(&one.raw);
        let id = &message.server_id;
        let body = bench.mailbox.body(id).await.unwrap().unwrap();
        assert_eq!(body.content.trim_end(), one.text, "{raw}");
        let mut whole = Vec::new();
        bench
            .mailbox
            .download(id, None, &mut whole, 100_000, |_| ())
            .await
            .unwrap();
        assert_eq!(whole, one.raw, "{raw}");
        let files = bench.mailbox.attachments(id).await.unwrap();
        assert_eq!(files.len(), one.files.len(), "{raw}");
        for (file, (name, content)) in files.iter().zip(&one.files) {
            let mut out = Vec::new();
            bench
                .mailbox
                .download(id, Some(&file.server_id), &mut out, 100_000, |_| ())
                .await
                .unwrap();
            assert_eq!((file.file_name.as_str(), &out), (*name, content), "{raw}");
        }
    }
    bench.stop().await;
}

/// A file with a pattern, compared as it comes: none of it is kept.
struct Compared {
    at: usize,
}

const PATTERN: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz01234";
const PATTERN_LINE: &str =
    "QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVphYmNkZWZnaGlqa2xtbm9wcXJzdHV2d3h5ejAxMjM0\r\n";

impl AsyncWrite for Compared {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        for byte in bytes {
            assert_eq!(*byte, PATTERN[self.at % PATTERN.len()], "at {}", self.at);
            self.at += 1;
        }
        Poll::Ready(Ok(bytes.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

/// A mail with a file of so many lines, 57 bytes each.
fn heavy(number: u32, lines: usize) -> Vec<u8> {
    format!(
        "Message-ID: <{number}@example.org>\r\nFrom: bo@example.org\r\nSubject: Number {number}\r\n\
         MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\n\r\nSee the file\r\n--b\r\n\
         Content-Type: application/zip; name=\"big.zip\"\r\nContent-Disposition: attachment\r\n\
         Content-Transfer-Encoding: base64\r\n\r\n{}--b--\r\n",
        PATTERN_LINE.repeat(lines)
    )
    .into_bytes()
}

#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers.sh"]
async fn a_large_file_comes_whole_or_not_at_all() {
    // About 30 MB on its way.
    const LINES: usize = 390_000;
    let mut bench = Bench::new("large").await;
    bench.other.add(INBOX, &heavy(1, LINES), &[]).await;
    bench.other.add(INBOX, &heavy(2, 40_000), &[]).await;
    bench.start().await;
    let mailbox = bench.mailbox.clone();
    let one = bench.message(INBOX, 1).await.server_id;
    let body = mailbox.body(&one).await.unwrap().unwrap();
    assert_eq!(body.content.trim_end(), "See the file");
    let files = mailbox.attachments(&one).await.unwrap();
    let size = (LINES * PATTERN.len()) as u64;
    assert!(files[0].size.abs_diff(size) < 200, "{}", files[0].size);
    let zip = files[0].server_id.clone();

    // The user closes the window at different moments; what comes after is not harmed.
    for moment in [1, 5, 12] {
        let (began, mut begins) = mpsc::unbounded_channel();
        let mut out = Compared { at: 0 };
        let download = mailbox.download(&one, Some(&zip), &mut out, u64::MAX, |_| {
            began.send(()).unwrap();
        });
        let enough = async {
            for _ in 0..moment {
                begins.recv().await.unwrap();
            }
        };
        tokio::select! {
            biased;
            () = enough => {}
            done = download => panic!("{done:?}"),
        }
    }
    let mut out = Compared { at: 0 };
    let mut last = 0;
    let done = mailbox
        .download(&one, Some(&zip), &mut out, u64::MAX, |now| {
            assert!(now.received >= last);
            last = now.received;
        })
        .await;
    assert_eq!((done.unwrap(), out.at as u64, last), (size, size, size));
    let mut out = Compared { at: 0 };
    let error = mailbox
        .download(&one, Some(&zip), &mut out, 1_000_000, |_| ())
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        DownloadError::TooLarge { limit: 1_000_000 }
    ));
    assert!(out.at <= 1_000_000);

    // Another program takes the message away while its file is on its way here.
    let two = bench.message(INBOX, 2).await.server_id;
    let (mut far, mut near) = tokio::io::duplex(1_000);
    let (removed, download) = tokio::join!(
        async {
            let mut some = [0; 500];
            near.read_exact(&mut some).await.unwrap();
            bench.other.remove(INBOX, 2).await;
            let mut rest = Vec::new();
            near.read_to_end(&mut rest).await.unwrap();
            500 + rest.len()
        },
        async {
            let done = mailbox
                .download(&two, Some(&zip), &mut far, u64::MAX, |_| ())
                .await;
            drop(far);
            done
        }
    );
    match download {
        // The server kept it for whoever was reading.
        Ok(size) => assert_eq!(
            (size, removed),
            ((40_000 * PATTERN.len()) as u64, 40_000 * PATTERN.len())
        ),
        Err(DownloadError::Provider(error)) => assert_eq!(error.kind(), ErrorKind::NotFound),
        Err(error) => panic!("{error:?}"),
    }
    assert_eq!(mailbox.body(&two).await.unwrap(), None);
    let error = mailbox.attachments(&two).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
    bench.stop().await;
}

async fn search(
    mailbox: &Client<Nobody>,
    text: &str,
    folder: Option<&ServerId>,
) -> Vec<(ServerId, String)> {
    let query = Query::parse(text);
    let places = Places {
        accounts: &[],
        folders: &[],
    };
    let now = "2026-03-10T12:00[UTC]".parse().unwrap();
    let calendar = Calendar::at(&now, jiff::civil::Weekday::Monday);
    let search = Search {
        query: &query,
        places: &places,
        calendar: &calendar,
    };
    let Found {
        messages, is_cut, ..
    } = mailbox.search(search, folder, None).await.unwrap();
    assert!(!is_cut);
    let mut found: Vec<_> = messages
        .into_iter()
        .map(|placed| {
            let message = placed.message;
            (message.server_id, message.subject.to_string())
        })
        .collect();
    found.sort_by(|one, other| one.1.cmp(&other.1));
    found
}

#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers.sh"]
async fn the_server_finds_what_the_engine_brought() {
    let mut bench = Bench::new("found").await;
    for number in [1, 2, 3] {
        bench.other.add(INBOX, &letter(number), &[]).await;
    }
    let turkish = "Message-ID: <4@example.org>\r\nFrom: bo@example.org\r\nSubject: Number 4\r\n\
                   MIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\ng\u{fc}ne\u{15f} hello\r\n";
    bench.other.add(ARCHIVE, turkish.as_bytes(), &[]).await;
    bench.start().await;
    let mailbox = bench.mailbox.clone();
    let mut wanted = Vec::new();
    for number in [1, 2, 3] {
        let one = bench.message(INBOX, number).await;
        wanted.push((one.server_id, one.subject.to_string()));
    }
    let inbox = bench.folder(INBOX).await.server_id;
    let archived = bench.message(ARCHIVE, 4).await;
    let archived = (archived.server_id, archived.subject.to_string());
    assert_eq!(search(&mailbox, "hello", Some(&inbox)).await, wanted);
    // The word of one letter is not looked for by every server: more may be found, and never less.
    let found = search(&mailbox, "subject:\"number 2\"", None).await;
    assert!(found.contains(&wanted[1]), "{found:?}");
    assert_eq!(
        search(&mailbox, "g\u{fc}ne\u{15f}", None).await,
        std::slice::from_ref(&archived)
    );
    assert_eq!(search(&mailbox, "nobodywrotethis", None).await, []);
    wanted.push(archived);
    assert_eq!(search(&mailbox, "hello", None).await, wanted);
    // One that went is not found any more, and a folder that went is said to be gone.
    bench.other.remove(INBOX, 2).await;
    wanted.remove(1);
    assert_eq!(search(&mailbox, "hello", None).await, wanted);
    bench.stop().await;
}

/// Drafts and the copy in Sent, as whoever writes calls for them: the engine brings here what is there.
#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers.sh"]
async fn a_draft_and_a_sent_mail_are_there_once() {
    let mut bench = Bench::new("own").await;
    bench.start().await;
    let own = bench.mailbox.own_copies().unwrap().clone();
    let drafts = bench.folder("Drafts").await;
    let sent = bench.folder("Sent").await;
    assert_eq!(
        (drafts.role, sent.role),
        (FolderRole::Drafts, FolderRole::SentItems)
    );
    let write = |version: u32| letter(version);
    let id =
        |version: u32| my_mail_model::InternetId::new(&format!("<{version}@example.org>")).unwrap();
    let mut old: Option<OwnCopy> = None;
    for version in 1..=3 {
        let raw = write(version);
        let message = OwnMessage {
            internet_id: &id(version),
            source: &mut raw.as_slice(),
            size: raw.len() as u64,
            date: None,
            was_tried: false,
        };
        let kept = own
            .save_draft(&drafts.server_id, old.as_ref(), message)
            .await
            .unwrap();
        let Kept::There(copy) = kept.new else {
            panic!("{kept:?}");
        };
        let was = if version == 1 {
            OldDraft::None
        } else {
            OldDraft::Removed
        };
        assert_eq!(kept.old, was);
        assert_eq!(copy.internet_id, id(version));
        old = Some(copy);
    }
    assert_eq!(bench.other.count("Drafts").await, 1);
    // The user opens the folder, and the draft is under the id that saving it gave.
    let old = old.unwrap();
    bench.engine().open(Some(ListScope::Folder(drafts.id)));
    bench.until("Drafts", |all| all.len() == 1).await;
    let [draft] = bench.messages("Drafts").await.try_into().unwrap();
    assert_eq!(draft.server_id, old.server_id);
    // Another program writes on in it: what it wrote stays, and so does what is written here.
    bench.other.remove("Drafts", 3).await;
    bench.other.add("Drafts", &letter(33), &[Flag::Draft]).await;
    let raw = write(4);
    let message = OwnMessage {
        internet_id: &id(4),
        source: &mut raw.as_slice(),
        size: raw.len() as u64,
        date: None,
        was_tried: false,
    };
    let kept = own
        .save_draft(&drafts.server_id, Some(&old), message)
        .await
        .unwrap();
    assert_eq!(kept.old, OldDraft::Gone);
    assert_eq!(bench.other.count("Drafts").await, 2);
    // It was sent: the copy is filed once, whoever is asked and however often, and the draft goes.
    let mut ids = Vec::new();
    for was_tried in [false, true] {
        let again: Client<Nobody> = client(&bench.user).await.into();
        again
            .paths()
            .unwrap()
            .renew(bench.store.folder_addresses(bench.account).await.unwrap());
        let message = OwnMessage {
            internet_id: &id(4),
            source: &mut raw.as_slice(),
            size: raw.len() as u64,
            date: None,
            was_tried,
        };
        let own = again.own_copies().unwrap();
        ids.push(own.file_sent(&sent.server_id, message).await.unwrap());
    }
    assert_eq!(ids[0], ids[1]);
    let copies = bench.other.all("Sent").await;
    assert_eq!((copies.len(), copies[0].flags.seen), (1, true));
    let Kept::There(draft) = kept.new else {
        panic!("{:?}", kept.new);
    };
    assert_eq!(own.remove_draft(&draft).await.unwrap(), OldDraft::Removed);
    assert_eq!(bench.other.count("Drafts").await, 1);
    bench.stop().await;
}

/// What the script asked for is what runs: a configuration nobody noticed would test the same thing twice.
#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers.sh"]
async fn the_server_is_the_one_that_was_asked_for() {
    let bench = Bench::new("asked").await;
    let can = [
        Feature::QResync,
        Feature::CondStore,
        Feature::Move,
        Feature::UidPlus,
    ]
    .map(|feature| bench.other.0.can(feature));
    let wanted = match real::var("MY_MAIL_SERVER").as_str() {
        "everything" => [true; 4],
        "no-qresync" => [false, true, true, true],
        "no-condstore" => [false, false, false, true],
        "no-uidplus" => [true, true, false, false],
        // GreenMail is what it is.
        _ => return,
    };
    assert_eq!(can, wanted);
}

/// What lies between my-mail and the server: it can keep an answer back and break, and it can hide that the server moves by itself.
#[derive(Clone, Default)]
struct Line(Arc<Mutex<Fault>>);

#[derive(Default)]
struct Fault {
    /// The server does the first command that has this in it, and its answer is lost.
    command: Option<&'static str>,
    /// It was lost: nothing gets through from then on.
    is_down: bool,
}

impl Line {
    fn fault(&self) -> std::sync::MutexGuard<'_, Fault> {
        self.0.lock().unwrap()
    }

    fn to(&self, server: ImapServer, tls: &TlsClient) -> ImapServer {
        let (line, real, tls) = (self.clone(), server.clone(), tls.clone());
        let pipes = Pipes::new(move || {
            let (near, far) = tokio::io::duplex(256 * 1024);
            let (line, real, tls) = (line.clone(), real.clone(), tls.clone());
            tokio::spawn(async move { line.carry(&real, &tls, far).await });
            near
        });
        ImapServer {
            security: Security::NoneForTests,
            pipes: Some(pipes),
            ..server
        }
    }

    async fn carry(&self, server: &ImapServer, tls: &TlsClient, mut here: DuplexStream) {
        if self.fault().is_down {
            return;
        }
        let there = tls.connect(&server.host, server.port, &server.reach, server.trust);
        let mut there = there.await.unwrap();
        let (mut asked, mut said) = (vec![0; 64 * 1024], vec![0; 64 * 1024]);
        // The tag of the command whose answer is kept back, and what came since.
        let mut lost: Option<(Vec<u8>, Vec<u8>)> = None;
        loop {
            tokio::select! {
                read = here.read(&mut asked) => {
                    let Ok(size @ 1..) = read else { return };
                    let bytes = &asked[..size];
                    {
                        let mut fault = self.fault();
                        if fault.is_down {
                            return;
                        }
                        if fault.command.is_some_and(|command| has(bytes, command)) {
                            fault.command = None;
                            let tag = bytes.split(|byte| *byte == b' ').next().unwrap();
                            lost = Some((tag.to_vec(), Vec::new()));
                        }
                    }
                    if there.write_all(bytes).await.is_err() || there.flush().await.is_err() {
                        return;
                    }
                }
                read = there.read(&mut said) => {
                    let Ok(size @ 1..) = read else { return };
                    let bytes = &said[..size];
                    if let Some((tag, since)) = &mut lost {
                        since.extend_from_slice(bytes);
                        let mut lines = since.split(|byte| *byte == b'\n');
                        if lines.any(|line| line.starts_with(tag) && line.ends_with(b"\r")) {
                            self.fault().is_down = true;
                            return;
                        }
                        continue;
                    }
                    let mut bytes = bytes.to_vec();
                    if has(&bytes, "CAPABILITY") {
                        let text = String::from_utf8(bytes).unwrap();
                        bytes = text.replace(" MOVE", "").replace(" IMAP4rev2", "").into_bytes();
                    }
                    if here.write_all(&bytes).await.is_err() {
                        return;
                    }
                }
            }
        }
    }
}

fn has(bytes: &[u8], text: &str) -> bool {
    bytes
        .windows(text.len())
        .any(|part| part == text.as_bytes())
}

/// The condition for accounts at mail servers: a server without `MOVE` copies a message, the answer is lost, my-mail ends, and before it starts
/// again the user marks the message, and leaves it, wants it back or into the bin, and folders are numbered anew. It is there once, where he
/// wants it, and marked.
#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers.sh"]
async fn a_message_whose_move_was_cut_off_is_there_once() {
    const WORK: &str = "Work";
    let mut number = 0;
    for command in ["UID COPY", "UID STORE", "UID EXPUNGE"] {
        for wanted in [ARCHIVE, WORK, TRASH] {
            for anew in [&[][..], &[WORK], &[ARCHIVE], &[WORK, ARCHIVE]] {
                // Another program that makes a folder anew takes away what only waited to be removed.
                if command != "UID COPY" && !anew.is_empty() {
                    continue;
                }
                let context = format!("{command}, to {wanted}, anew {anew:?}");
                number += 1;
                let mut bench = Bench::new(&format!("cut-off-{number}")).await;
                if command == "UID EXPUNGE" && !bench.other.0.can(Feature::UidPlus) {
                    continue;
                }
                bench
                    .other
                    .0
                    .create_folder(&named(WORK), None)
                    .await
                    .unwrap();
                for number in [1, 2] {
                    bench.other.add(WORK, &letter(number), &[]).await;
                }
                let line = Line::default();
                bench.line = Some(line.clone());
                bench.start().await;
                bench.until(WORK, |all| all.len() == 2).await;
                let one = bench.message(WORK, 1).await;
                let archive = bench.folder(ARCHIVE).await.id;
                line.fault().command = Some(command);
                bench.act(&one, MailAction::MoveTo(archive)).await;
                bench.engine().changed();
                let began = Instant::now();
                while !line.fault().is_down {
                    assert!(began.elapsed() < PATIENCE, "{context}: it is not reached");
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                bench.act(&one, MailAction::Read(true)).await;
                if wanted != ARCHIVE {
                    let folder = bench.folder(wanted).await.id;
                    bench.act(&one, MailAction::MoveTo(folder)).await;
                }
                bench.stop().await;
                // The copy was made: what follows is about two of them.
                assert_eq!(bench.other.count(ARCHIVE).await, 1, "{context}");
                if command == "UID COPY" {
                    assert_eq!(bench.other.count(WORK).await, 2, "{context}");
                }

                for name in anew {
                    let mails = [letter(1), letter(2)];
                    let count = if *name == WORK { 2 } else { 1 };
                    bench.other.number_anew(name, &mails[..count]).await;
                }
                line.fault().is_down = false;
                bench.start().await;
                bench.sent().await;
                assert_eq!(bench.failures().await, 0, "{context}");
                for name in [WORK, ARCHIVE, TRASH] {
                    let all = bench.other.all(name).await;
                    let mut there: Vec<_> = all
                        .iter()
                        .map(|record| (has(&record.header.0, "<1@example.org>"), record.flags.seen))
                        .collect();
                    there.sort_unstable();
                    let mut expected = Vec::new();
                    if name == WORK {
                        expected.push((false, false));
                    }
                    if name == wanted {
                        expected.push((true, true));
                    }
                    assert_eq!(there, expected, "{context}: {name}");
                }
                bench.engine().refresh();
                for name in [WORK, ARCHIVE, TRASH] {
                    let count = usize::from(name == WORK) + usize::from(name == wanted);
                    bench.until(name, |all| all.len() == count).await;
                }
                assert!(bench.message(wanted, 1).await.read, "{context}");
                bench.stop().await;
            }
        }
    }
}
