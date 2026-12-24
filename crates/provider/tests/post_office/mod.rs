//! One mail provider on this computer, with both its doors: an outgoing server (SMTP) and the mailbox behind it (IMAP). What the
//! first takes, the second shows, in Sent and in the Inbox, or not, as real providers differ. For tests that send a message
//! while anything goes wrong, and ask afterwards what the truth is.
//!
//! - [`PostOffice::imap`] is the server of `crates/imap/tests`, with its own tricks: an `APPEND` whose answer is lost, a silence, and so on.
//! - [`PostOffice::trouble`] is what goes wrong at the outgoing server, once, at a [`Moment`]; [`PostOffice::cut_after`] ends every
//!   conversation after any byte.
//! - [`PostOffice::taken`] is what it is responsible for, **once for each time it took it**, whatever it answered.
//! - What a client must never do is kept, and fails the test in the end.
//!
//! From another crate: `#[path = ".../provider/tests/post_office/mod.rs"] mod post_office;`.

#![allow(dead_code, reason = "each test program uses a part of it")]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "a tool of the tests: a wrong use of it has to end the test"
)]

#[path = "../../../imap/tests/common/mod.rs"]
pub(crate) mod imap;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use my_mail_net::{Host, Reach, Trust};
use my_mail_smtp::{Security, Server};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio::time::sleep;

use imap::{Fake, Folder, USER};

/// The line a server adds on top of what it took.
const WAY: &[u8] =
    b"Received: from client by mail.example.org with ESMTPSA; Thu, 24 Dec 2026 08:00:00 +0000\r\n";

/// Where something goes wrong at the outgoing server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Moment {
    /// Somebody connects.
    Greeting,
    SignIn,
    Sender,
    /// This recipient, counted from 0.
    Recipient(usize),
    Data,
    /// So many bytes of the message came, or its end.
    Inside(usize),
    /// The whole message came.
    End,
}

/// What goes wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trouble {
    /// "Not now" (`4xx`), and nothing is done.
    Later,
    /// "No" (`5xx`), and nothing is done.
    Never,
    /// Nothing is done or said any more, and the connection stays.
    Silence,
    /// The connection ends, and nothing was done.
    Cut,
    /// It is done, and the connection ends before the answer.
    DoneAndCut,
    /// It is done, and nothing is said any more.
    DoneAndSilence,
    /// It is done, after a time.
    Slow(Duration),
    /// It is done once, and the answer comes twice.
    Twice,
    /// It is done, and then the server says "no" behind its "yes".
    TakesBack,
}

/// Whether a copy of what was sent comes into Sent by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Keeps {
    /// As most servers: the client puts it there.
    Nothing,
    /// As Gmail does.
    AtOnce,
    After(Duration),
}

/// Who handed a message over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum By {
    Us,
    /// Another device of the same user.
    Another,
}

/// A message the server is responsible for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Taken {
    pub(crate) by: By,
    pub(crate) from: String,
    pub(crate) to: Vec<String>,
    /// Exactly the bytes that came.
    pub(crate) message: Vec<u8>,
}

struct World {
    keeps: Keeps,
    /// How long what is new is not found by a search, though it is there.
    search_lags: Duration,
    most_bytes: usize,
    takes_8bit: bool,
    takes_international: bool,
    troubles: Vec<(Moment, Trouble)>,
    cut_in: Option<usize>,
    cut_out: Option<usize>,
    taken: Vec<Taken>,
    commands: Vec<String>,
    /// How many copies are still to come into a folder.
    on_the_way: usize,
    violations: Vec<String>,
}

/// The provider. Its servers end with it.
pub(crate) struct PostOffice {
    /// The mailbox, with the folders Sent, Drafts, INBOX, Trash and Archive.
    pub(crate) imap: Fake,
    world: Arc<Mutex<World>>,
    port: u16,
    listening: JoinHandle<()>,
}

impl Drop for PostOffice {
    fn drop(&mut self) {
        self.listening.abort();
        if !std::thread::panicking() {
            let violations = std::mem::take(&mut lock(&self.world).violations);
            assert!(violations.is_empty(), "never allowed: {violations:?}");
        }
    }
}

fn lock(world: &Mutex<World>) -> MutexGuard<'_, World> {
    world.lock().unwrap_or_else(PoisonError::into_inner)
}

impl PostOffice {
    /// Opens it. `capabilities` are those of the mailbox (`imap::EVERYTHING`, `imap::BARE` …).
    pub(crate) async fn open(capabilities: &str, keeps: Keeps) -> Self {
        let imap = Fake::new(capabilities);
        let sent = Folder::new("\\Sent");
        imap.state().folders.insert("Sent".to_owned(), sent);
        let world = Arc::new(Mutex::new(World {
            keeps,
            search_lags: Duration::ZERO,
            most_bytes: 1_000_000,
            takes_8bit: true,
            takes_international: true,
            troubles: Vec::new(),
            cut_in: None,
            cut_out: None,
            taken: Vec::new(),
            commands: Vec::new(),
            on_the_way: 0,
            violations: Vec::new(),
        }));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let clerk = Clerk {
            world: Arc::clone(&world),
            mailbox: imap.clone(),
        };
        let listening = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(clerk.clone().serve(stream));
            }
        });
        Self {
            imap,
            world,
            port,
            listening,
        }
    }

    /// Where to send to. The user and the password are those of the mailbox.
    pub(crate) fn server(&self) -> Server {
        Server {
            host: Host::new("127.0.0.1").unwrap(),
            port: self.port,
            security: Security::PretendTls,
            reach: Reach::Anywhere,
            trust: Trust::System,
        }
    }

    /// The next time it comes to this moment, this goes wrong, once.
    pub(crate) fn trouble(&self, moment: Moment, trouble: Trouble) {
        lock(&self.world).troubles.push((moment, trouble));
    }

    /// Takes back what was to go wrong and did not. How much that was.
    pub(crate) fn end_troubles(&self) -> usize {
        std::mem::take(&mut lock(&self.world).troubles).len()
    }

    /// Every conversation from now on ends after so many bytes were heard, or said. `None`: it does not.
    pub(crate) fn cut_after(&self, heard: Option<usize>, said: Option<usize>) {
        let mut world = lock(&self.world);
        (world.cut_in, world.cut_out) = (heard, said);
    }

    pub(crate) fn keeps(&self, keeps: Keeps) {
        lock(&self.world).keeps = keeps;
    }

    /// Its search finds what is new only after this time.
    pub(crate) fn search_lags(&self, time: Duration) {
        lock(&self.world).search_lags = time;
    }

    /// What it takes: the largest message, text outside ASCII, addresses outside ASCII.
    pub(crate) fn takes(&self, most_bytes: usize, takes_8bit: bool, takes_international: bool) {
        let mut world = lock(&self.world);
        world.most_bytes = most_bytes;
        world.takes_8bit = takes_8bit;
        world.takes_international = takes_international;
    }

    /// Everything it took, in order.
    pub(crate) fn taken(&self) -> Vec<Taken> {
        lock(&self.world).taken.clone()
    }

    /// Forgets what it took and heard, for another go. The mailbox stays as it is.
    pub(crate) fn forget(&self) {
        let mut world = lock(&self.world);
        world.taken.clear();
        world.commands.clear();
    }

    /// Every command to the outgoing server, without what signs in.
    pub(crate) fn commands(&self) -> Vec<String> {
        lock(&self.world).commands.clone()
    }

    /// Waits until every copy is where it belongs.
    pub(crate) async fn settled(&self) {
        while lock(&self.world).on_the_way > 0 {
            sleep(Duration::from_millis(2)).await;
        }
    }

    // ----- Other devices and strangers -----

    /// Another device changes a draft: it gets another number. `None` when it is gone.
    pub(crate) fn edit_elsewhere(&self, uid: u32, message: &[u8]) -> Option<u32> {
        self.imap.folder("Drafts", |drafts| {
            drafts.remove(uid)?;
            let new = drafts.add(message);
            drafts.flag(new, "\\Draft", true);
            Some(new)
        })
    }

    /// Another device throws a draft away. Whether it was there.
    pub(crate) fn delete_elsewhere(&self, uid: u32) -> bool {
        self.imap
            .folder("Drafts", |drafts| drafts.remove(uid).is_some())
    }

    /// Another device sends a draft as it is: it goes from Drafts, and a copy is in Sent. Whether it was there.
    pub(crate) fn send_elsewhere(&self, uid: u32) -> bool {
        let Some(mail) = self.imap.folder("Drafts", |drafts| drafts.remove(uid)) else {
            return false;
        };
        lock(&self.world).taken.push(Taken {
            by: By::Another,
            from: USER.to_owned(),
            to: Vec::new(),
            message: mail.raw.clone(),
        });
        self.imap.folder("Sent", |sent| file(sent, &mail.raw));
        true
    }

    /// A stranger's message with the `Message-ID` of this one lies in `folder`: with another text and size, and another date unless
    /// `is_dated_alike`. Its number.
    pub(crate) fn twin(&self, folder: &str, of: &[u8], is_dated_alike: bool) -> u32 {
        let id = field(of, "Message-ID").expect("a message with a name");
        let date = if is_dated_alike {
            field(of, "Date").expect("a message with a date")
        } else {
            "Fri, 01 Jan 2021 00:00:00 +0000".to_owned()
        };
        let text = "Not what it seems.\r\n".repeat(5_000 + of.len() / 10);
        let twin = format!(
            "From: Eve <eve@example.net>\r\nTo: {USER}\r\nSubject: Twin\r\nDate: {date}\r\n\
             Message-ID: {id}\r\nContent-Type: text/plain\r\n\r\n{text}"
        );
        self.imap
            .folder(folder, |folder| folder.add(twin.as_bytes()))
    }
}

/// The value of a header field that stands on one line.
pub(crate) fn field(message: &[u8], name: &str) -> Option<String> {
    String::from_utf8_lossy(message)
        .lines()
        .take_while(|line| !line.is_empty())
        .find_map(|line| {
            let (known, value) = line.split_once(':')?;
            let is_it = known.eq_ignore_ascii_case(name);
            is_it.then(|| value.trim().to_owned())
        })
}

fn file(folder: &mut Folder, message: &[u8]) -> u32 {
    let uid = folder.add(message);
    folder.flag(uid, "\\Seen", true);
    uid
}

/// Answers whoever connects.
#[derive(Clone)]
struct Clerk {
    world: Arc<Mutex<World>>,
    mailbox: Fake,
}

/// The conversation is over.
struct Over;

struct Talk {
    clerk: Clerk,
    stream: TcpStream,
    unread: Vec<u8>,
    heard: usize,
    said: usize,
    from: Option<String>,
    asked_for: usize,
    to: Vec<String>,
}

impl Clerk {
    fn world(&self) -> MutexGuard<'_, World> {
        lock(&self.world)
    }

    async fn serve(self, stream: TcpStream) {
        let mut talk = Talk {
            clerk: self,
            stream,
            unread: Vec::new(),
            heard: 0,
            said: 0,
            from: None,
            asked_for: 0,
            to: Vec::new(),
        };
        let _ = talk.run().await;
        // One that is only dropped with something unread resets, and the last answer is lost with it.
        let _ = talk.stream.shutdown().await;
    }

    fn planned(&self, moment: Moment) -> Option<Trouble> {
        let mut world = self.world();
        let at = world.troubles.iter().position(|(at, _)| *at == moment)?;
        Some(world.troubles.remove(at).1)
    }

    /// What was to go wrong once so much of a message came.
    fn planned_inside(&self, came: usize, is_whole: bool) -> Option<Trouble> {
        let mut world = self.world();
        let at = world.troubles.iter().position(
            |(at, _)| matches!(at, Moment::Inside(bytes) if *bytes <= came || is_whole),
        )?;
        Some(world.troubles.remove(at).1)
    }

    fn never(&self, what: &str) {
        self.world().violations.push(what.to_owned());
    }

    /// Takes a message: from now on it is delivered, whatever is said about it.
    fn take(&self, taken: Taken) {
        let mut stored = WAY.to_vec();
        stored.extend_from_slice(&taken.message);
        let is_to_us = taken.to.iter().any(|to| to.eq_ignore_ascii_case(USER));
        let keeps = {
            let mut world = self.world();
            world.taken.push(taken);
            world.keeps
        };
        if is_to_us {
            self.put("INBOX", &stored);
        }
        match keeps {
            Keeps::Nothing => {}
            Keeps::AtOnce => self.put("Sent", &stored),
            Keeps::After(time) => {
                self.world().on_the_way += 1;
                let clerk = self.clone();
                tokio::spawn(async move {
                    sleep(time).await;
                    clerk.put("Sent", &stored);
                    clerk.world().on_the_way -= 1;
                });
            }
        }
    }

    fn put(&self, name: &str, message: &[u8]) {
        let lag = self.world().search_lags;
        let uid = {
            let mut state = self.mailbox.state();
            let folder = state.folders.get_mut(name).unwrap();
            let uid = if name == "Sent" {
                file(folder, message)
            } else {
                folder.add(message)
            };
            if !lag.is_zero() {
                let not_yet = state.not_searchable.entry(name.to_owned()).or_default();
                not_yet.insert(uid);
            }
            uid
        };
        if !lag.is_zero() {
            let (mailbox, name) = (self.mailbox.clone(), name.to_owned());
            tokio::spawn(async move {
                sleep(lag).await;
                if let Some(not_yet) = mailbox.state().not_searchable.get_mut(&name) {
                    not_yet.remove(&uid);
                }
            });
        }
    }
}

impl Talk {
    async fn run(&mut self) -> Result<(), Over> {
        self.answer(Moment::Greeting, "220 mail.example.org ready\r\n", || {})
            .await?;
        let mut is_in = false;
        loop {
            let line = self.line().await?;
            let name = line.split([' ', ':']).next().unwrap().to_ascii_uppercase();
            let shown = if name == "AUTH" {
                "AUTH"
            } else {
                line.as_str()
            };
            self.clerk.world().commands.push(shown.to_owned());
            if !is_in && ["MAIL", "RCPT", "DATA"].contains(&name.as_str()) {
                self.clerk.never("a message before the sign-in");
            }
            match name.as_str() {
                "EHLO" => {
                    let hello = self.hello();
                    self.say(&hello).await?;
                }
                "AUTH" => is_in = self.sign_in(&line).await?,
                "MAIL" => self.sender(&line).await?,
                "RCPT" => self.recipient(&line).await?,
                "DATA" => self.data().await?,
                "RSET" => {
                    self.from = None;
                    self.say("250 2.0.0 ok\r\n").await?;
                }
                "NOOP" => self.say("250 2.0.0 ok\r\n").await?,
                "QUIT" => return self.say("221 2.0.0 bye\r\n").await,
                _ => {
                    self.clerk.never(&format!("a command nobody knows: {name}"));
                    self.say("502 5.5.1 what?\r\n").await?;
                }
            }
        }
    }

    fn hello(&self) -> String {
        let world = self.clerk.world();
        let mut hello = format!(
            "250-mail.example.org greets you\r\n250-PIPELINING\r\n250-SIZE {}\r\n",
            world.most_bytes
        );
        if world.takes_8bit {
            hello.push_str("250-8BITMIME\r\n");
        }
        if world.takes_international {
            hello.push_str("250-SMTPUTF8\r\n");
        }
        hello.push_str("250-AUTH PLAIN\r\n250 ENHANCEDSTATUSCODES\r\n");
        hello
    }

    async fn sign_in(&mut self, line: &str) -> Result<bool, Over> {
        let words = if let Some(words) = line.split(' ').nth(2) {
            words.to_owned()
        } else {
            self.say("334 \r\n").await?;
            self.line().await?
        };
        let password = self.clerk.mailbox.state().password.clone();
        let expected = format!("\0{USER}\0{password}");
        let answer = if BASE64.decode(words).ok().as_deref() == Some(expected.as_bytes()) {
            "235 2.7.0 welcome\r\n"
        } else {
            "535 5.7.8 not you\r\n"
        };
        self.answer(Moment::SignIn, answer, || {}).await
    }

    async fn sender(&mut self, line: &str) -> Result<(), Over> {
        if self.from.is_some() {
            self.clerk.never("MAIL twice");
        }
        let most = self.clerk.world().most_bytes;
        let size = line.split(' ').find_map(|word| word.strip_prefix("SIZE="));
        let answer = if size.is_some_and(|size| size.parse::<usize>().unwrap() > most) {
            "552 5.3.4 too large\r\n"
        } else {
            "250 2.1.0 ok\r\n"
        };
        if self.answer(Moment::Sender, answer, || {}).await? {
            self.from = Some(path(line));
            self.asked_for = 0;
            self.to.clear();
        }
        Ok(())
    }

    async fn recipient(&mut self, line: &str) -> Result<(), Over> {
        if self.from.is_none() {
            // Behind a sender that was refused, in one breath.
            return self.say("503 5.5.1 who from?\r\n").await;
        }
        let moment = Moment::Recipient(self.asked_for);
        self.asked_for += 1;
        if self.answer(moment, "250 2.1.5 ok\r\n", || {}).await? {
            self.to.push(path(line));
        }
        Ok(())
    }

    async fn data(&mut self) -> Result<(), Over> {
        if self.from.is_none() || self.to.is_empty() {
            return self.say("554 5.5.1 nobody to send to\r\n").await;
        }
        if !self.answer(Moment::Data, "354 go\r\n", || {}).await? {
            return Ok(());
        }
        let message = self.message().await?;
        let taken = Taken {
            by: By::Us,
            from: self.from.take().unwrap_or_default(),
            to: std::mem::take(&mut self.to),
            message,
        };
        if taken.message.len() > self.clerk.world().most_bytes {
            return self.say("552 5.3.4 too large\r\n").await;
        }
        let clerk = self.clerk.clone();
        let ok = "250 2.0.0 queued as 4711\r\n";
        self.answer(Moment::End, ok, || clerk.take(taken)).await?;
        Ok(())
    }

    /// The bytes of a message, as they were before dots were doubled.
    async fn message(&mut self) -> Result<Vec<u8>, Over> {
        let end = loop {
            // The line end of `DATA` counts as the one before the first line.
            let end = if self.unread.starts_with(b".\r\n") {
                Some(0)
            } else {
                let found = self.unread.windows(5).position(|five| five == b"\r\n.\r\n");
                found.map(|at| at + 2)
            };
            let came = end.unwrap_or(self.unread.len());
            if let Some(trouble) = self.clerk.planned_inside(came, end.is_some()) {
                self.troubled_inside(trouble).await?;
                continue;
            }
            match end {
                Some(end) => break end,
                None => self.hear().await?,
            }
        };
        let wire: Vec<u8> = self.unread.drain(..end + 3).take(end).collect();
        let is_bare = wire.iter().enumerate().any(|(at, byte)| match byte {
            b'\n' => at == 0 || wire[at - 1] != b'\r',
            b'\r' => wire.get(at + 1) != Some(&b'\n'),
            _ => false,
        });
        if is_bare {
            self.clerk.never("half a line end");
        }
        let lines: Vec<&[u8]> = wire
            .split_inclusive(|byte| *byte == b'\n')
            .map(|line| line.strip_prefix(b".").unwrap_or(line))
            .collect();
        if lines.iter().any(|line| line.len() > 1000) {
            self.clerk.never("a line that is too long");
        }
        let message = lines.concat();
        if !message.is_ascii() && !self.clerk.world().takes_8bit {
            self.clerk.never("letters outside ASCII");
        }
        Ok(message)
    }

    async fn troubled_inside(&mut self, trouble: Trouble) -> Result<(), Over> {
        match trouble {
            Trouble::Slow(time) => {
                sleep(time).await;
                Ok(())
            }
            Trouble::Silence | Trouble::DoneAndSilence => self.silence().await,
            // Real servers do that when their disk is full, and hang up.
            Trouble::Later => {
                self.say("452 4.3.1 no room\r\n").await?;
                Err(Over)
            }
            Trouble::Never => {
                self.say("554 5.6.0 not this\r\n").await?;
                Err(Over)
            }
            Trouble::Cut | Trouble::DoneAndCut | Trouble::Twice | Trouble::TakesBack => Err(Over),
        }
    }

    /// Does something and answers, or whatever goes wrong at this moment. Whether it was done and answered with yes.
    async fn answer(
        &mut self,
        moment: Moment,
        ordinary: &str,
        deed: impl FnOnce(),
    ) -> Result<bool, Over> {
        // What is refused anyway stays refused.
        let is_yes = ordinary.starts_with(['2', '3']);
        let planned = self.clerk.planned(moment);
        match planned {
            Some(Trouble::Later) => {
                self.say("451 4.3.0 not now\r\n").await?;
                return Ok(false);
            }
            Some(Trouble::Never) => {
                self.say("550 5.1.1 no\r\n").await?;
                return Ok(false);
            }
            Some(Trouble::Silence) => return self.silence().await,
            Some(Trouble::Cut) => return Err(Over),
            Some(Trouble::Slow(time)) => sleep(time).await,
            _ => {}
        }
        if is_yes {
            deed();
        }
        match planned {
            Some(Trouble::DoneAndCut) => return Err(Over),
            Some(Trouble::DoneAndSilence) => return self.silence().await,
            Some(Trouble::Twice) => self.say(&ordinary.repeat(2)).await?,
            Some(Trouble::TakesBack) => {
                self.say(&format!("{ordinary}451 4.3.0 or rather not\r\n"))
                    .await?;
            }
            _ => self.say(ordinary).await?,
        }
        Ok(is_yes)
    }

    /// Says nothing until the client gives up.
    async fn silence<T>(&mut self) -> Result<T, Over> {
        loop {
            self.hear().await?;
        }
    }

    async fn say(&mut self, words: &str) -> Result<(), Over> {
        let cut = self.clerk.world().cut_out.unwrap_or(usize::MAX);
        let bytes = words.as_bytes();
        let part = &bytes[..cut.saturating_sub(self.said).min(bytes.len())];
        self.said += part.len();
        self.stream.write_all(part).await.map_err(|_| Over)?;
        if part.len() < bytes.len() {
            Err(Over)
        } else {
            Ok(())
        }
    }

    async fn hear(&mut self) -> Result<(), Over> {
        let cut = self.clerk.world().cut_in.unwrap_or(usize::MAX);
        let mut space = vec![0; cut.saturating_sub(self.heard).min(16 * 1024)];
        if space.is_empty() {
            return Err(Over);
        }
        let read = self.stream.read(&mut space).await.map_err(|_| Over)?;
        if read == 0 {
            return Err(Over);
        }
        self.heard += read;
        self.unread.extend_from_slice(&space[..read]);
        Ok(())
    }

    async fn line(&mut self) -> Result<String, Over> {
        loop {
            if let Some(end) = self.unread.windows(2).position(|two| two == b"\r\n") {
                let line: Vec<u8> = self.unread.drain(..end + 2).take(end).collect();
                return Ok(String::from_utf8_lossy(&line).into_owned());
            }
            self.hear().await?;
        }
    }
}

/// The address in `MAIL FROM:<…>` or `RCPT TO:<…>`.
fn path(line: &str) -> String {
    let (_, rest) = line.split_once('<').unwrap_or_default();
    rest.split_once('>').unwrap_or_default().0.to_owned()
}
