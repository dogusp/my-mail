//! A small IMAP server in memory. It does what the RFCs say for the commands the client uses, with any
//! set of extensions, and what no healthy server does when a test asks for it: cut the connection
//! after any byte, do something and not say so, say something else, or nothing at all.
//!
//! `EXPUNGE` and `CLOSE` must never be sent. The server answers such a command with `BAD`, goes on, and
//! the test fails at its end: a server that only stopped would look like a lost connection.

#![allow(
    dead_code,
    unreachable_pub,
    clippy::unused_async_trait_impl,
    reason = "every test file uses a part of it, and a double has nothing to wait for"
)]

mod gmail;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use my_mail_imap::{
    Connection, CredentialUnavailable, Credentials, FolderRef, Greeted, ImapClient, ImapError,
    ImapServer, MailboxName, Pipes, Security, Uid, UidSet, UidValidity,
};
use my_mail_net::{Credential, Host, SecureStream, TlsClient};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::Notify;

#[allow(unused_imports, reason = "each test file uses a different part")]
pub use gmail::{BIN, DRAFTS, LABELLED, SENT, SPAM, words};

pub const EVERYTHING: &str = "IMAP4rev1 SASL-IR AUTH=PLAIN LITERAL- ENABLE CONDSTORE QRESYNC UIDPLUS MOVE IDLE \
     LIST-EXTENDED LIST-STATUS SPECIAL-USE CREATE-SPECIAL-USE ESEARCH NAMESPACE UNSELECT REPLACE";
pub const CONDSTORE: &str =
    "IMAP4rev1 AUTH=PLAIN CONDSTORE UIDPLUS MOVE IDLE SPECIAL-USE ESEARCH NAMESPACE UNSELECT";
pub const PLAIN: &str = "IMAP4rev1 AUTH=PLAIN UIDPLUS MOVE IDLE UNSELECT";
pub const BARE: &str = "IMAP4rev1";

pub const USER: &str = "ann@example.org";
pub const PASSWORD: &str = "correct horse";

/// When every message arrived that no test says something else of.
pub const RECEIVED: &str = "01-Mar-2026 10:00:00 +0000";

/// A server like Gmail.
pub const GMAIL: &str = "IMAP4rev1 UIDPLUS MOVE ESEARCH X-GM-EXT-1";
pub const ALL_MAIL: &str = "[Gmail]/All Mail";

#[derive(Debug, Clone)]
pub struct Mail {
    pub uid: u32,
    pub flags: BTreeSet<String>,
    pub modseq: u64,
    pub raw: Vec<u8>,
    /// When it arrived.
    pub received: String,
    /// What its parts are, where it is more than a line of text.
    pub parts: Option<Parts>,
    /// The size the server names, where it is another than the real one.
    pub said_size: Option<usize>,
    /// Gmail's numbers of the message and of its conversation.
    pub gmail: Option<(u64, u64)>,
    /// Its labels at Gmail, as the protocol writes them.
    pub labels: String,
}

/// How the server describes a mail with parts, and what it gives for each section.
#[derive(Debug, Clone, Default)]
pub struct Parts {
    /// The `BODYSTRUCTURE`.
    pub structure: String,
    pub sections: BTreeMap<String, Vec<u8>>,
}

#[derive(Debug, Clone)]
pub struct Folder {
    pub validity: u32,
    pub next: u32,
    pub modseq: u64,
    pub mails: Vec<Mail>,
    pub vanished: Vec<(u64, u32)>,
    pub attributes: String,
    pub subscribed: bool,
    pub read_only: bool,
}

impl Folder {
    pub fn new(attributes: &str) -> Self {
        Self {
            validity: 7,
            next: 1,
            modseq: 10,
            mails: Vec::new(),
            vanished: Vec::new(),
            attributes: attributes.to_owned(),
            subscribed: true,
            read_only: false,
        }
    }

    pub fn add(&mut self, raw: &[u8]) -> u32 {
        let uid = self.next;
        self.next += 1;
        self.modseq += 1;
        self.mails.push(Mail {
            uid,
            flags: BTreeSet::new(),
            modseq: self.modseq,
            raw: raw.to_vec(),
            received: RECEIVED.to_owned(),
            parts: None,
            said_size: None,
            gmail: None,
            labels: String::new(),
        });
        uid
    }

    pub fn flag(&mut self, uid: u32, flag: &str, set: bool) {
        self.modseq += 1;
        let modseq = self.modseq;
        if let Some(mail) = self.mails.iter_mut().find(|mail| mail.uid == uid) {
            let changed = if set {
                mail.flags.insert(flag.to_owned())
            } else {
                mail.flags.remove(flag)
            };
            if changed {
                mail.modseq = modseq;
            }
        }
    }

    pub fn remove(&mut self, uid: u32) -> Option<Mail> {
        let at = self.mails.iter().position(|mail| mail.uid == uid)?;
        self.modseq += 1;
        self.vanished.push((self.modseq, uid));
        Some(self.mails.remove(at))
    }

    pub fn uids(&self) -> Vec<u32> {
        self.mails.iter().map(|mail| mail.uid).collect()
    }
}

/// What to do instead of, or besides, the ordinary answer.
#[derive(Debug, Clone)]
pub enum Trick {
    /// These lines; `{tag}` is the command's tag. The command is not carried out.
    Say(String),
    /// These lines before the ordinary answer.
    First(String),
    /// The ordinary answer, with a part of it replaced.
    Swap(&'static str, &'static str),
    /// Something happens first, by somebody else; then the ordinary answer.
    Meanwhile(fn(&mut State)),
    /// Carry it out, then cut the connection without a word.
    DoAndCut,
    /// The same, and then nobody gets through any more ([`State::is_down`]).
    DoAndGo,
    /// Cut the connection without carrying it out.
    Cut,
    /// Never answer.
    Silence,
    /// Wait before the ordinary answer.
    Late(Duration),
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "what a test asks for, one by one"
)]
pub struct State {
    pub greeting: String,
    pub capabilities: String,
    pub capabilities_before: Option<String>,
    pub folders: BTreeMap<String, Folder>,
    pub password: String,
    /// Every command that came, without its tag.
    pub commands: Vec<String>,
    /// The next command that contains the text gets the trick, once.
    pub tricks: Vec<(String, Trick)>,
    /// Every connection ends at its next command, and a new one at once.
    pub is_down: bool,
    /// The connection is cut after so many bytes came in, or went out.
    pub cut_input: Option<usize>,
    pub cut_output: Option<usize>,
    pub connections: usize,
    pub most_connections: usize,
    pub sign_ins: usize,
    pub namespace: String,
    /// Lines for whoever idles.
    pub news: Vec<String>,
    /// The most messages it looks at for one command (RFC 9738), the newest first, and whether it says
    /// how far it came.
    pub message_limit: Option<(usize, bool)>,
    /// A message that makes every `FETCH` fail that includes it.
    pub refused_with: Option<u32>,
    /// How far its number of messages is off, always.
    pub miscounts: i64,
    /// The lines it puts on top of a message it is given to keep.
    pub adds: Vec<u8>,
    /// What its search does not find yet, by folder, though it is there.
    pub not_searchable: BTreeMap<String, BTreeSet<u32>>,
    /// It rests so long after every 8 KB.
    pub rests: Option<Duration>,
    /// At Gmail: a message that is there already in every byte becomes no second one. Google says nothing about that.
    pub puts_together: bool,
    /// Folders are labels ([`Fake::labelled`]).
    pub labelled: bool,
    /// A change of labels is no change that `CONDSTORE` tells of.
    pub quiet_labels: bool,
    /// What the client must never do, and did.
    pub violations: Vec<String>,
}

impl State {
    /// Gives a new message its number, or that of the one it is the same as, and puts it into All Mail.
    pub fn keep_as_gmail(&mut self, folder: &str, uid: u32) {
        let is_new = |name: &str, mail: &Mail| name != folder || mail.uid != uid;
        let raw = |mail: &&Mail| mail.uid == uid;
        let raw = self.folders[folder]
            .mails
            .iter()
            .find(raw)
            .unwrap()
            .raw
            .clone();
        let all = self.folders.iter();
        let mut all = all.flat_map(|(name, own)| own.mails.iter().map(move |mail| (name, mail)));
        let twin = all.find(|(name, mail)| is_new(name, mail) && mail.raw == raw);
        let twin = twin.and_then(|(_, mail)| mail.gmail);
        let count = self
            .folders
            .values()
            .map(|own| u64::from(own.next))
            .sum::<u64>();
        let ids = twin
            .filter(|_| self.puts_together)
            .unwrap_or((1_000 + count, 9_000 + count));
        for (name, own) in &mut self.folders {
            if gmail::is_aside(name) && name != folder {
                own.mails.retain(|mail| mail.gmail != Some(ids));
            }
            for mail in own.mails.iter_mut().filter(|_| name == folder) {
                if mail.uid == uid {
                    mail.gmail = Some(ids);
                }
            }
        }
        if let Some(all) = self
            .folders
            .get_mut(ALL_MAIL)
            .filter(|_| folder != ALL_MAIL && !gmail::is_aside(folder))
            && !all.mails.iter().any(|mail| mail.gmail == Some(ids))
        {
            all.add(&raw);
            all.mails.last_mut().unwrap().gmail = Some(ids);
        }
    }

    fn counted(&self, messages: usize) -> i64 {
        (i64::try_from(messages).unwrap() + self.miscounts).max(0)
    }
}

pub struct Fake {
    state: Arc<Mutex<State>>,
    changed: Arc<Notify>,
    /// Whether this is a test's own handle, and not one of a running connection.
    is_first: bool,
}

impl Clone for Fake {
    fn clone(&self) -> Self {
        Self {
            state: Arc::clone(&self.state),
            changed: Arc::clone(&self.changed),
            is_first: false,
        }
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        if self.is_first && !std::thread::panicking() {
            let violations = std::mem::take(&mut self.state().violations);
            assert!(violations.is_empty(), "never allowed: {violations:?}");
        }
    }
}

/// For tests that cut a connection after every number of bytes: no conversation of theirs is longer,
/// so whoever comes here would go on for ever.
pub fn next_size(size: &mut usize) -> usize {
    assert!(*size < 20_000, "it never got through");
    *size += 1;
    *size - 1
}

pub fn mail(id: u32) -> Vec<u8> {
    format!(
        "Message-ID: <m{id}@example.org>\r\nSubject: Number {id}\r\nFrom: Bo <bo@example.org>\r\n\
         Content-Type: text/plain\r\n\r\nHello number {id}\r\n"
    )
    .into_bytes()
}

impl Fake {
    pub fn new(capabilities: &str) -> Self {
        let mut folders = BTreeMap::new();
        for (name, attributes) in [
            ("INBOX", ""),
            ("Archive", "\\Archive"),
            ("Trash", "\\Trash"),
            ("Drafts", "\\Drafts"),
        ] {
            folders.insert(name.to_owned(), Folder::new(attributes));
        }
        Self {
            state: Arc::new(Mutex::new(State {
                greeting: "* OK ready".to_owned(),
                capabilities: capabilities.to_owned(),
                capabilities_before: None,
                folders,
                password: PASSWORD.to_owned(),
                commands: Vec::new(),
                tricks: Vec::new(),
                is_down: false,
                cut_input: None,
                cut_output: None,
                connections: 0,
                most_connections: 100,
                sign_ins: 0,
                namespace: r#"(("" "/")) NIL NIL"#.to_owned(),
                news: Vec::new(),
                message_limit: None,
                refused_with: None,
                adds: Vec::new(),
                not_searchable: BTreeMap::new(),
                rests: None,
                miscounts: 0,
                puts_together: false,
                labelled: false,
                quiet_labels: false,
                violations: Vec::new(),
            })),
            changed: Arc::new(Notify::new()),
            is_first: true,
        }
    }

    /// One that is like Gmail: every message is in All Mail too, but for the bin and spam.
    pub fn gmail() -> Self {
        let fake = Self::new(GMAIL);
        for (name, attributes) in [
            (ALL_MAIL, "\\All"),
            ("[Gmail]/Spam", "\\Junk"),
            ("[Gmail]/Sent Mail", "\\Sent"),
        ] {
            let mut state = fake.state();
            state
                .folders
                .insert(name.to_owned(), Folder::new(attributes));
        }
        fake
    }

    pub fn with_mails(capabilities: &str, count: u32) -> Self {
        let fake = Self::new(capabilities);
        for id in 1..=count {
            fake.inbox(|inbox| inbox.add(&mail(id)));
        }
        fake
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn inbox<T>(&self, change: impl FnOnce(&mut Folder) -> T) -> T {
        self.folder("INBOX", change)
    }

    pub fn folder<T>(&self, name: &str, change: impl FnOnce(&mut Folder) -> T) -> T {
        change(self.state().folders.get_mut(name).unwrap())
    }

    pub fn trick(&self, command: &str, trick: Trick) {
        self.state().tricks.push((command.to_owned(), trick));
    }

    /// Tells whoever idles.
    pub fn tell(&self, line: &str) {
        self.state().news.push(line.to_owned());
        self.changed.notify_waiters();
    }

    pub fn count(&self, command: &str) -> usize {
        self.state()
            .commands
            .iter()
            .filter(|given| given.contains(command))
            .count()
    }

    pub fn server(port: u16) -> ImapServer {
        let host = Host::new("127.0.0.1").unwrap();
        ImapServer::new(host, port, Security::NoneForTests)
    }

    /// A connection over a pipe, so that a paused clock works.
    pub async fn greet(&self) -> Result<Greeted, ImapError> {
        let (client, server) = tokio::io::duplex(256 * 1024);
        tokio::spawn(self.clone().serve(server));
        Greeted::over(&Self::server(143), SecureStream::pipe(client)).await
    }

    pub async fn connect(&self) -> Connection {
        self.try_connect().await.unwrap()
    }

    pub async fn try_connect(&self) -> Result<Connection, ImapError> {
        self.greet().await?.sign_in(&credential(PASSWORD)).await
    }

    /// A client whose connections are pipes, as those of [`Fake::greet`]. Its tests pause the clock:
    /// against the real one, a machine that is busy for some seconds makes every limit run out.
    pub async fn client(&self) -> ImapClient<Arc<Passwords>> {
        self.client_with(Arc::new(Passwords::new(&[PASSWORD])))
            .await
    }

    pub async fn client_with<C: Credentials>(&self, credentials: C) -> ImapClient<C> {
        let tls = TlsClient::load().await.unwrap();
        let mut server = Self::server(143);
        let fake = self.clone();
        server.pipes = Some(Pipes::new(move || {
            let (client, server) = tokio::io::duplex(256 * 1024);
            tokio::spawn(fake.clone().serve(server));
            client
        }));
        ImapClient::new(server, tls, credentials, None)
    }

    pub async fn serve<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(self, stream: S) {
        self.state().connections += 1;
        let mut talk = Talk {
            fake: self.clone(),
            stream,
            open: None,
            seen: Vec::new(),
            qresync: false,
            input: 0,
            output: 0,
            greeted: false,
        };
        // Whatever ends it, the connection is closed.
        let ended = tokio::spawn(async move { talk.run().await.is_ok() }).await;
        if let Err(error) = ended
            && error.is_panic()
        {
            let violation = "a command this server cannot make sense of".to_owned();
            self.state().violations.push(violation);
        }
        self.state().connections -= 1;
    }
}

pub fn credential(password: &str) -> Credential {
    Credential::password(USER, password.to_owned().into()).unwrap()
}

/// Passwords handed out one after the other; the last one stays.
pub struct Passwords {
    left: Mutex<Vec<String>>,
    /// Whether a refused one is followed by the next, as a token is.
    pub renews: bool,
}

impl Passwords {
    pub fn new(passwords: &[&str]) -> Self {
        Self {
            left: Mutex::new(passwords.iter().rev().map(ToString::to_string).collect()),
            renews: passwords.len() > 1,
        }
    }

    pub fn set(&self, password: &str) {
        *self.left.lock().unwrap() = vec![password.to_owned()];
    }
}

impl Credentials for Passwords {
    async fn credential(&self) -> Result<Credential, CredentialUnavailable> {
        Ok(credential(self.left.lock().unwrap().last().unwrap()))
    }

    async fn refused(&self, _: &Credential) -> bool {
        let mut left = self.left.lock().unwrap();
        if self.renews && left.len() > 1 {
            left.pop();
            return true;
        }
        false
    }
}

pub fn inbox() -> MailboxName {
    MailboxName::inbox()
}

pub fn named(name: &str) -> MailboxName {
    MailboxName::new(name).unwrap()
}

pub fn validity(value: u32) -> UidValidity {
    UidValidity::new(value).unwrap()
}

pub fn at(name: &MailboxName) -> FolderRef<'_> {
    FolderRef {
        name,
        validity: validity(7),
    }
}

pub fn uid(value: u32) -> Uid {
    Uid::new(value).unwrap()
}

pub fn uids(values: impl IntoIterator<Item = u32>) -> UidSet {
    values.into_iter().map(uid).collect()
}

pub fn numbers(set: &UidSet) -> Vec<u32> {
    set.iter().map(Uid::get).collect()
}

/// A word, a string or a bracketed list of a command.
#[derive(Debug, Clone)]
struct Token(Vec<u8>);

impl Token {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0).into_owned()
    }
}

struct Cut;

struct Talk<S> {
    fake: Fake,
    stream: S,
    open: Option<String>,
    /// The UIDs this connection knows of, in order of their places.
    seen: Vec<u32>,
    qresync: bool,
    input: usize,
    output: usize,
    greeted: bool,
}

impl<S: AsyncRead + AsyncWrite + Unpin> Talk<S> {
    async fn say(&mut self, text: &str) -> Result<(), Cut> {
        let mut bytes = text.as_bytes();
        let limit = self.fake.state().cut_output;
        let cut = limit.is_some_and(|limit| self.output + bytes.len() > limit);
        if let Some(limit) = limit.filter(|_| cut) {
            bytes = &bytes[..limit - self.output];
        }
        self.output += bytes.len();
        self.stream.write_all(bytes).await.map_err(|_| Cut)?;
        self.stream.flush().await.map_err(|_| Cut)?;
        if cut { Err(Cut) } else { Ok(()) }
    }

    async fn byte(&mut self) -> Result<u8, Cut> {
        if self.fake.state().cut_input == Some(self.input) {
            return Err(Cut);
        }
        let byte = self.stream.read_u8().await.map_err(|_| Cut)?;
        self.input += 1;
        if self.input.is_multiple_of(8 * 1024) {
            let rest = self.fake.state().rests;
            if let Some(rest) = rest {
                tokio::time::sleep(rest).await;
            }
        }
        Ok(byte)
    }

    async fn line(&mut self) -> Result<Vec<u8>, Cut> {
        let mut line = Vec::new();
        while !line.ends_with(b"\r\n") {
            line.push(self.byte().await?);
        }
        line.truncate(line.len() - 2);
        Ok(line)
    }

    /// A command: its tokens, and how it looks in the log.
    async fn command(&mut self) -> Result<(Vec<Token>, String), Cut> {
        let mut tokens: Vec<Token> = Vec::new();
        let mut log = Vec::new();
        let mut depth = 0_usize;
        loop {
            let line = self.line().await?;
            let literal = line.strip_suffix(b"}").and_then(|inner| {
                let open = inner.iter().rposition(|b| *b == b'{')?;
                let text = std::str::from_utf8(&inner[open + 1..]).ok()?;
                let plus = text.ends_with('+');
                Some((
                    open,
                    text.trim_end_matches('+').parse::<usize>().ok()?,
                    plus,
                ))
            });
            let part = literal.map_or(line.as_slice(), |(open, _, _)| &line[..open]);
            log.extend_from_slice(part);
            split(part, &mut tokens, &mut depth);
            let Some((_, size, plus)) = literal else {
                return Ok((tokens, String::from_utf8_lossy(&log).into_owned()));
            };
            if !plus {
                self.say("+ go on\r\n").await?;
            }
            let mut bytes = Vec::with_capacity(size);
            for _ in 0..size {
                bytes.push(self.byte().await?);
            }
            write!(StringOf(&mut log), "<{size}>").unwrap();
            tokens.push(Token(bytes));
        }
    }

    async fn run(&mut self) -> Result<(), Cut> {
        if self.fake.state().is_down {
            return Err(Cut);
        }
        let greeting = self.fake.state().greeting.clone();
        self.say(&format!("{greeting}\r\n")).await?;
        self.greeted = true;
        loop {
            let (tokens, log) = self.command().await?;
            let tag = tokens[0].text();
            let given = log.split_once(' ').map_or(log.as_str(), |(_, rest)| rest);
            let given = given.to_owned();
            let trick = {
                let mut state = self.fake.state();
                if state.is_down {
                    return Err(Cut);
                }
                state.commands.push(given.clone());
                state
                    .tricks
                    .iter()
                    .position(|(command, _)| given.contains(command.as_str()))
                    .map(|at| state.tricks.remove(at).1)
            };
            let mut cut = false;
            let mut swap = ("", "");
            match trick {
                Some(Trick::Say(lines)) => {
                    self.say(&lines.replace("{tag}", &tag)).await?;
                    continue;
                }
                Some(Trick::First(lines)) => self.say(&lines).await?,
                Some(Trick::Meanwhile(change)) => change(&mut self.fake.state()),
                Some(Trick::Swap(from, to)) => swap = (from, to),
                Some(Trick::DoAndCut) => cut = true,
                Some(Trick::DoAndGo) => {
                    self.fake.state().is_down = true;
                    cut = true;
                }
                Some(Trick::Cut) => return Err(Cut),
                Some(Trick::Silence) => std::future::pending().await,
                Some(Trick::Late(time)) => tokio::time::sleep(time).await,
                None => {}
            }
            let name = tokens[1].text().to_ascii_uppercase();
            match name.as_str() {
                "IDLE" => {
                    self.idle(&tag).await?;
                    continue;
                }
                "AUTHENTICATE" => {
                    let words = if let Some(words) = tokens.get(3) {
                        words.text()
                    } else {
                        self.say("+ \r\n").await?;
                        String::from_utf8(self.line().await?).unwrap()
                    };
                    let answer = self.sign_in(&tag, &words);
                    self.say(&answer).await?;
                    continue;
                }
                _ => {}
            }
            let answer = self.answer(&tag, &name, &tokens[2..]);
            if cut {
                return Err(Cut);
            }
            self.say(&answer.replacen(swap.0, swap.1, 1)).await?;
            if name == "LOGOUT" {
                return Ok(());
            }
        }
    }

    fn sign_in(&mut self, tag: &str, words: &str) -> String {
        use base64::Engine as _;
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(words)
            .unwrap();
        let mut state = self.fake.state();
        state.sign_ins += 1;
        if decoded != format!("\0{USER}\0{}", state.password).into_bytes() {
            return format!("{tag} NO [AUTHENTICATIONFAILED] wrong for {USER}\r\n");
        }
        if state.connections > state.most_connections {
            return format!("{tag} NO [LIMIT] too many\r\n");
        }
        format!("{tag} OK [CAPABILITY {}] welcome\r\n", state.capabilities)
    }

    /// `EXISTS`, `EXPUNGE` and flags of what others did since this connection last looked.
    fn catch_up(&mut self) -> String {
        let mut said = String::new();
        let Some(name) = &self.open else {
            return said;
        };
        let state = self.fake.state();
        let Some(folder) = state.folders.get(name) else {
            return said;
        };
        let now = folder.uids();
        let gone: Vec<u32> = self
            .seen
            .iter()
            .copied()
            .filter(|uid| !now.contains(uid))
            .collect();
        for uid in gone {
            let place = self.seen.iter().position(|seen| *seen == uid).unwrap();
            self.seen.remove(place);
            if self.qresync {
                write!(said, "* VANISHED {uid}\r\n").unwrap();
            } else {
                write!(said, "* {} EXPUNGE\r\n", place + 1).unwrap();
            }
        }
        if now.len() != self.seen.len() {
            write!(said, "* {} EXISTS\r\n", state.counted(now.len())).unwrap();
            self.seen = now;
        }
        said
    }

    async fn idle(&mut self, tag: &str) -> Result<(), Cut> {
        self.say("+ idling\r\n").await?;
        let fake = self.fake.clone();
        loop {
            let changed = fake.changed.notified();
            let mut news = self.catch_up();
            for line in std::mem::take(&mut fake.state().news) {
                write!(news, "{line}\r\n").unwrap();
            }
            if !news.is_empty() {
                self.say(&news).await?;
            }
            tokio::select! {
                line = self.line() => {
                    assert_eq!(line?, b"DONE");
                    return self.say(&format!("{tag} OK idled\r\n")).await;
                }
                () = changed => {}
                () = tokio::time::sleep(Duration::from_millis(50)) => {}
            }
        }
    }

    #[allow(clippy::too_many_lines, reason = "a table of commands")]
    fn answer(&mut self, tag: &str, name: &str, args: &[Token]) -> String {
        let has = |feature: &str| {
            self.fake
                .state()
                .capabilities
                .split(' ')
                .any(|known| known == feature)
        };
        let ok = format!("{tag} OK done\r\n");
        match name {
            "CAPABILITY" => {
                let state = self.fake.state();
                let signed_in = state.sign_ins > 0;
                let capabilities = match &state.capabilities_before {
                    Some(before) if !signed_in => before,
                    _ => &state.capabilities,
                };
                format!("* CAPABILITY {capabilities}\r\n{ok}")
            }
            "LOGIN" => {
                let mut state = self.fake.state();
                state.sign_ins += 1;
                if args[0].text() == USER && args[1].text() == state.password {
                    ok
                } else {
                    format!("{tag} NO LOGIN failed for {}\r\n", args[0].text())
                }
            }
            "ENABLE" => {
                self.qresync = args.iter().any(|arg| arg.text() == "QRESYNC") && has("QRESYNC");
                let what = if self.qresync { " QRESYNC" } else { "" };
                format!("* ENABLED{what}\r\n{ok}")
            }
            "NOOP" | "NOTIFY" => format!("{}{ok}", self.catch_up()),
            "LOGOUT" => format!("* BYE bye\r\n{ok}"),
            "NAMESPACE" => format!("* NAMESPACE {}\r\n{ok}", self.fake.state().namespace),
            "UNSELECT" => {
                self.open = None;
                ok
            }
            "LIST" => self.list(args, &ok),
            "STATUS" => {
                let name = args[0].text();
                assert_ne!(Some(&name), self.open.as_ref(), "STATUS of the open folder");
                match self.fake.state().folders.get(&name) {
                    Some(folder) => format!("{}{ok}", status(&name, folder)),
                    None => format!("{tag} NO [NONEXISTENT] none\r\n"),
                }
            }
            "SELECT" => self.select(tag, args),
            "CREATE" => {
                let mut state = self.fake.state();
                let name = args[0].text();
                if state.folders.contains_key(&name) {
                    return format!("{tag} NO [ALREADYEXISTS] it is there\r\n");
                }
                let role = args.get(1).map(Token::text).unwrap_or_default();
                let role = role.trim_start_matches("(USE (").trim_end_matches("))");
                state.folders.insert(name, Folder::new(role));
                ok
            }
            "RENAME" => {
                let mut state = self.fake.state();
                let (from, to) = (args[0].text(), args[1].text());
                if state.folders.contains_key(&to) {
                    return format!("{tag} NO [ALREADYEXISTS] it is there\r\n");
                }
                let Some(folder) = state.folders.remove(&from) else {
                    return format!("{tag} NO [NONEXISTENT] none\r\n");
                };
                state.folders.insert(to.clone(), folder);
                // With everything in it.
                let below = format!("{from}/");
                let inside: Vec<String> = state
                    .folders
                    .keys()
                    .filter(|name| name.starts_with(&below))
                    .cloned()
                    .collect();
                for name in inside {
                    let folder = state.folders.remove(&name).unwrap();
                    state.folders.insert(name.replacen(&from, &to, 1), folder);
                }
                ok
            }
            "DELETE" => {
                assert_ne!(Some(args[0].text()), self.open, "deleting the open folder");
                let mut state = self.fake.state();
                let name = args[0].text();
                match state.folders.remove(&name) {
                    Some(_) => {
                        if state.labelled {
                            state.forget_label(&name);
                        }
                        ok
                    }
                    None => format!("{tag} NO [NONEXISTENT] none\r\n"),
                }
            }
            "SUBSCRIBE" | "UNSUBSCRIBE" => {
                if let Some(folder) = self.fake.state().folders.get_mut(&args[0].text()) {
                    folder.subscribed = name == "SUBSCRIBE";
                }
                ok
            }
            "APPEND" => self.append(tag, args, None),
            "UID" => {
                let what = args[0].text().to_ascii_uppercase();
                let args = &args[1..];
                match what.as_str() {
                    "FETCH" => self.fetch(tag, args),
                    "SEARCH" => self.search(tag, args),
                    "STORE" => self.store(tag, args),
                    "COPY" | "MOVE" => self.transfer(tag, args, what == "MOVE"),
                    "EXPUNGE" => {
                        if !has("UIDPLUS") {
                            return self.never(tag, "UID EXPUNGE without UIDPLUS");
                        }
                        let wanted = self.set(&args[0].text());
                        let is_aside = self.open.as_deref().is_some_and(gmail::is_aside);
                        if self.fake.state().labelled && !is_aside {
                            return self.never(tag, "UID EXPUNGE of a label");
                        }
                        self.with_open(|folder| {
                            for uid in wanted {
                                let marked = folder.mails.iter().any(|mail| {
                                    mail.uid == uid && mail.flags.contains("\\Deleted")
                                });
                                if marked {
                                    folder.remove(uid);
                                }
                            }
                        });
                        format!("{}{ok}", self.catch_up())
                    }
                    "REPLACE" => {
                        let old: u32 = args[0].text().parse().unwrap();
                        self.append(tag, &args[1..], Some(old))
                    }
                    other => panic!("UID {other} is not known"),
                }
            }
            "EXPUNGE" | "CLOSE" => self.never(tag, name),
            other => format!("{tag} BAD {other} is not known\r\n"),
        }
    }

    fn never(&self, tag: &str, what: &str) -> String {
        self.fake.state().violations.push(what.to_owned());
        format!("{tag} BAD never\r\n")
    }

    /// The part of `wanted` the server looks at in one command, and what it says about the rest.
    fn limited(&self, wanted: &mut Vec<u32>) -> String {
        let limit = self.fake.state().message_limit;
        let Some((limit, says_how_far)) = limit.filter(|(limit, _)| wanted.len() > *limit) else {
            return String::new();
        };
        wanted.drain(..wanted.len() - limit);
        if says_how_far {
            format!("[MESSAGELIMIT {limit} {}] ", wanted[0])
        } else {
            format!("[MESSAGELIMIT {limit}] ")
        }
    }

    fn with_open<T>(&self, change: impl FnOnce(&mut Folder) -> T) -> T {
        let mut state = self.fake.state();
        change(state.folders.get_mut(self.open.as_ref().unwrap()).unwrap())
    }

    /// UIDs of the open folder in a set such as `1:3,7:*`.
    fn set(&self, text: &str) -> Vec<u32> {
        self.with_open(|folder| {
            let last = folder.mails.last().map_or(0, |mail| mail.uid);
            pick(text, last, &folder.uids())
        })
    }

    fn list(&mut self, args: &[Token], ok: &str) -> String {
        let extended = args.len() > 2;
        let wants_status = extended && args[3].text().contains("STATUS");
        let mut said = String::new();
        for (name, folder) in &self.fake.state().folders {
            let mut attributes = folder.attributes.clone();
            if extended && folder.subscribed {
                attributes.insert_str(0, "\\Subscribed ");
            }
            write!(said, "* LIST ({attributes}) \"/\" \"{name}\"\r\n").unwrap();
            if wants_status && !attributes.contains("oselect") {
                said.push_str(&status(name, folder));
            }
        }
        format!("{said}{ok}")
    }

    fn select(&mut self, tag: &str, args: &[Token]) -> String {
        let name = args[0].text();
        let was_open = self.open.take().is_some();
        let state = self.fake.state();
        let Some(folder) = state.folders.get(&name) else {
            return format!("{tag} NO no such folder\r\n");
        };
        let mut said = String::new();
        if was_open && self.qresync {
            said.push_str("* OK [CLOSED] the old one\r\n");
        }
        write!(
            said,
            "* FLAGS (\\Answered \\Flagged \\Deleted \\Seen \\Draft)\r\n* {} EXISTS\r\n* 0 RECENT\r\n\
             * OK [UIDVALIDITY {}] x\r\n* OK [UIDNEXT {}] x\r\n\
             * OK [PERMANENTFLAGS (\\Answered \\Flagged \\Deleted \\Seen \\Draft \\*)] x\r\n",
            state.counted(folder.mails.len()),
            folder.validity,
            folder.next
        )
        .unwrap();
        if state.capabilities.contains("CONDSTORE") {
            write!(said, "* OK [HIGHESTMODSEQ {}] x\r\n", folder.modseq).unwrap();
        }
        let options = args.get(1).map(Token::text).unwrap_or_default();
        if let Some(rest) = options.strip_prefix("(QRESYNC (") {
            let numbers: Vec<u64> = rest
                .trim_end_matches(')')
                .split(' ')
                .map(|number| number.parse().unwrap())
                .collect();
            if numbers[0] == u64::from(folder.validity) {
                let gone: Vec<String> = folder
                    .vanished
                    .iter()
                    .filter(|(modseq, _)| *modseq > numbers[1])
                    .map(|(_, uid)| uid.to_string())
                    .collect();
                if !gone.is_empty() {
                    write!(said, "* VANISHED (EARLIER) {}\r\n", gone.join(",")).unwrap();
                }
                for (place, mail) in folder.mails.iter().enumerate() {
                    if mail.modseq > numbers[1] {
                        write!(
                            said,
                            "* {} FETCH (UID {} FLAGS ({}) MODSEQ ({}))\r\n",
                            place + 1,
                            mail.uid,
                            joined(&mail.flags),
                            mail.modseq
                        )
                        .unwrap();
                    }
                }
            }
        }
        self.seen = folder.uids();
        let access = if folder.read_only {
            "READ-ONLY"
        } else {
            "READ-WRITE"
        };
        self.open = Some(name);
        format!("{said}{tag} OK [{access}] opened\r\n")
    }

    fn fetch(&mut self, tag: &str, args: &[Token]) -> String {
        let mut wanted = self.set(&args[0].text());
        let bad = self.fake.state().refused_with;
        if bad.is_some_and(|bad| wanted.contains(&bad)) {
            return format!("{tag} NO one of them is damaged\r\n");
        }
        let code = self.limited(&mut wanted);
        let items = args[1].text();
        let since: u64 = args.get(2).map_or(0, |rest| {
            let text = rest.text();
            let number = text
                .trim_start_matches("(CHANGEDSINCE ")
                .trim_end_matches(')');
            number.parse().unwrap()
        });
        let condstore = self.fake.state().capabilities.contains("CONDSTORE");
        let labels: BTreeMap<u32, String> = {
            let state = self.fake.state();
            let open = self.open.as_deref().unwrap();
            let mails = state.folders[open].mails.iter();
            mails
                .map(|mail| (mail.uid, state.shown_labels(open, mail)))
                .collect()
        };
        let said = self.with_open(|folder| {
            let mut said = String::new();
            for (place, mail) in folder.mails.iter().enumerate() {
                if !wanted.contains(&mail.uid) || mail.modseq <= since {
                    continue;
                }
                write!(said, "* {} FETCH (UID {}", place + 1, mail.uid).unwrap();
                if items.contains("FLAGS") {
                    write!(said, " FLAGS ({})", joined(&mail.flags)).unwrap();
                }
                if items.contains("MODSEQ") || (since > 0 && condstore) {
                    write!(said, " MODSEQ ({})", mail.modseq).unwrap();
                }
                if let Some((id, thread)) = mail.gmail.filter(|_| items.contains("X-GM-MSGID")) {
                    write!(said, " X-GM-MSGID {id} X-GM-THRID {thread}").unwrap();
                }
                if mail.gmail.is_some() && items.contains("X-GM-LABELS") {
                    write!(said, " X-GM-LABELS ({})", labels[&mail.uid]).unwrap();
                }
                if items.contains("RFC822.SIZE") {
                    let size = mail.said_size.unwrap_or(mail.raw.len());
                    write!(said, " RFC822.SIZE {size}").unwrap();
                }
                if items.contains("INTERNALDATE") {
                    write!(said, " INTERNALDATE \"{}\"", mail.received).unwrap();
                }
                if items.contains("BODYSTRUCTURE") {
                    let line = "(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 18 1 NIL NIL NIL NIL)";
                    let structure = mail.parts.as_ref().map_or(line, |parts| &parts.structure);
                    write!(said, " BODYSTRUCTURE {structure}").unwrap();
                }
                if let Some(at) = items.find("BODY.PEEK[") {
                    let rest = &items[at + 10..];
                    let (section, after) = rest.split_once(']').unwrap();
                    let own = mail
                        .parts
                        .as_ref()
                        .filter(|_| section.starts_with(|first: char| first.is_ascii_digit()));
                    let content = match own.map(|parts| parts.sections.get(section)) {
                        Some(Some(part)) => part.clone(),
                        Some(None) => {
                            write!(said, " BODY[{section}] NIL)\r\n").unwrap();
                            continue;
                        }
                        None => content(&mail.raw, section),
                    };
                    let (origin, content) = portion(after, &content);
                    write!(
                        said,
                        " BODY[{section}]{origin} {{{}}}\r\n{}",
                        content.len(),
                        String::from_utf8_lossy(content)
                    )
                    .unwrap();
                }
                said.push_str(")\r\n");
            }
            said
        });
        format!("{said}{tag} OK {code}done\r\n")
    }

    fn search(&mut self, tag: &str, args: &[Token]) -> String {
        let mut args: Vec<String> = args.iter().map(Token::text).collect();
        let mut ranges = false;
        if args[0] == "RETURN" {
            ranges = true;
            args.drain(..2);
        }
        if args[0] == "CHARSET" {
            args.drain(..2);
        }
        // Only below the messages it looked at the last time.
        let mut all = self.with_open(|folder| folder.uids());
        if args.len() > 2 && args[args.len() - 2] == "UID" {
            all = pick(&args.pop().unwrap(), u32::MAX, &all);
            args.pop();
        }
        let code = self.limited(&mut all);
        let mut found: Vec<u32> = self.with_open(|folder| {
            let mut keys = args.clone();
            keys.reverse();
            let mut found = folder.uids();
            while !keys.is_empty() {
                let right = matching(folder, &mut keys);
                found.retain(|uid| right.contains(uid));
            }
            found
        });
        found.retain(|uid| all.contains(uid));
        if let Some(name) = &self.open
            && let Some(not_yet) = self.fake.state().not_searchable.get(name)
            // By their numbers they are found at once.
            && ["HEADER", "TEXT", "SUBJECT", "FROM", "TO", "CC"].contains(&args[0].as_str())
        {
            found.retain(|uid| !not_yet.contains(uid));
        }
        let list: Vec<String> = found.iter().map(ToString::to_string).collect();
        if ranges {
            let all = if list.is_empty() {
                String::new()
            } else {
                format!(" ALL {}", list.join(","))
            };
            format!("* ESEARCH (TAG \"{tag}\") UID{all}\r\n{tag} OK {code}done\r\n")
        } else {
            format!("* SEARCH {}\r\n{tag} OK {code}done\r\n", list.join(" "))
        }
    }

    fn store(&mut self, tag: &str, args: &[Token]) -> String {
        let mut wanted = self.set(&args[0].text());
        let code = self.limited(&mut wanted);
        let how = args[1].text();
        if self.fake.state().labelled {
            let said = self.store_at_gmail(&wanted, &how, &args[2].text());
            return format!("{said}{tag} OK {code}stored\r\n");
        }
        assert!(["+FLAGS", "-FLAGS"].contains(&how.as_str()), "{how}");
        let flags = args[2].text();
        let shown = self.with_open(|folder| {
            let mut shown = String::new();
            for uid in wanted {
                // Another device may have taken it away since: a server says nothing of it then.
                let at = folder.mails.iter().position(|mail| mail.uid == uid);
                let Some(place) = at else {
                    continue;
                };
                for flag in flags.trim_matches(['(', ')']).split(' ') {
                    folder.flag(uid, flag, how.starts_with('+'));
                }
                let flags = joined(&folder.mails[place].flags);
                write!(
                    shown,
                    "* {} FETCH (UID {uid} FLAGS ({flags}))\r\n",
                    place + 1
                )
                .unwrap();
            }
            shown
        });
        format!("{shown}{tag} OK {code}stored\r\n")
    }

    /// Flags are the same in every folder, but for the mark of a deletion; labels are of the message.
    fn store_at_gmail(&mut self, wanted: &[u32], how: &str, list: &str) -> String {
        let open = self.open.clone().unwrap();
        let set = how.starts_with('+');
        let is_of_labels = how[1..] == *"X-GM-LABELS";
        assert!(is_of_labels || how[1..] == *"FLAGS", "{how}");
        let list = list.strip_prefix('(').unwrap().strip_suffix(')').unwrap();
        let mut state = self.fake.state();
        let mut said = String::new();
        for uid in wanted {
            let of = |state: &State| {
                let mails = &state.folders[&open].mails;
                let at = mails.iter().position(|mail| mail.uid == *uid)?;
                Some((at, mails[at].clone()))
            };
            let id = of(&state).unwrap().1.gmail.unwrap().0;
            for word in words(list) {
                if is_of_labels {
                    state.relabel(id, &word, set);
                } else if word == "\\Deleted" {
                    let folder = state.folders.get_mut(&open).unwrap();
                    folder.flag(*uid, &word, set);
                } else {
                    state.flag_at_gmail(id, &word, set);
                }
            }
            // One that lost the label of this folder is told of when the connection is next asked something.
            let Some((at, mail)) = of(&state) else {
                continue;
            };
            if is_of_labels {
                let labels = state.shown_labels(&open, &mail);
                said.push_str(&gmail::shown(at + 1, *uid, &labels));
            } else {
                let flags = joined(&mail.flags);
                write!(said, "* {} FETCH (UID {uid} FLAGS ({flags}))\r\n", at + 1).unwrap();
            }
        }
        said
    }

    fn transfer(&mut self, tag: &str, args: &[Token], moves: bool) -> String {
        let wanted = self.set(&args[0].text());
        let target = args[1].text();
        let open = self.open.clone().unwrap();
        let mut state = self.fake.state();
        if !state.folders.contains_key(&target) {
            return format!("{tag} NO [TRYCREATE] no such folder\r\n");
        }
        let mut pairs = Vec::new();
        for uid in wanted {
            if state.labelled {
                assert!(moves, "a label is given, and never by copying");
                let mails = &state.folders[&open].mails;
                let mail = mails.iter().find(|mail| mail.uid == uid).unwrap();
                let id = mail.gmail.unwrap().0;
                pairs.push((uid, state.move_at_gmail(id, &open, &target)));
                continue;
            }
            let source = state.folders.get_mut(&open).unwrap();
            let mail = if moves {
                source.remove(uid)
            } else {
                source.mails.iter().find(|mail| mail.uid == uid).cloned()
            };
            let mail = mail.unwrap();
            let folder = state.folders.get_mut(&target).unwrap();
            let new = folder.add(&mail.raw);
            let copy = folder.mails.last_mut().unwrap();
            copy.flags = mail.flags;
            copy.received = mail.received;
            pairs.push((uid, new));
        }
        let validity = state.folders[&target].validity;
        let uidplus = state.capabilities.contains("UIDPLUS");
        drop(state);
        let list = |which: fn(&(u32, u32)) -> u32| {
            pairs
                .iter()
                .map(|pair| which(pair).to_string())
                .collect::<Vec<_>>()
                .join(",")
        };
        let code = if pairs.is_empty() || !uidplus {
            String::new()
        } else {
            format!(
                "[COPYUID {validity} {} {}] ",
                list(|pair| pair.0),
                list(|pair| pair.1)
            )
        };
        if moves {
            let untagged = if code.is_empty() {
                String::new()
            } else {
                format!("* OK {code}moved\r\n")
            };
            format!("{untagged}{}{tag} OK done\r\n", self.catch_up())
        } else {
            format!("{tag} OK {code}copied\r\n")
        }
    }

    fn append(&mut self, tag: &str, args: &[Token], old: Option<u32>) -> String {
        let target = args[0].text();
        let mut state = self.fake.state();
        let uidplus = state.capabilities.contains("UIDPLUS");
        let stored = [&state.adds, args.last().unwrap().0.as_slice()].concat();
        let Some(folder) = state.folders.get_mut(&target) else {
            return format!("{tag} NO [TRYCREATE] no such folder\r\n");
        };
        let uid = folder.add(&stored);
        for arg in &args[1..args.len() - 1] {
            let text = arg.text();
            if let Some(flags) = text.strip_prefix('(') {
                let flags = flags.trim_end_matches(')').split(' ').map(str::to_owned);
                folder.mails.last_mut().unwrap().flags = flags.collect();
            } else {
                folder.mails.last_mut().unwrap().received = text;
            }
        }
        if let Some(old) = old {
            folder.remove(old);
        }
        let validity = folder.validity;
        if state.capabilities.contains("X-GM-EXT-1") {
            state.keep_as_gmail(&target, uid);
            if state.labelled {
                state.label_appended(&target, uid);
            }
        }
        drop(state);
        let code = if uidplus {
            format!("[APPENDUID {validity} {uid}] ")
        } else {
            String::new()
        };
        if old.is_some() {
            format!(
                "* OK {code}replaced\r\n{}{tag} OK done\r\n",
                self.catch_up()
            )
        } else {
            format!("{}{tag} OK {code}added\r\n", self.catch_up())
        }
    }
}

struct StringOf<'a>(&'a mut Vec<u8>);

impl std::fmt::Write for StringOf<'_> {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        self.0.extend_from_slice(text.as_bytes());
        Ok(())
    }
}

/// The messages for which the next key of a search is true. The keys stand in reverse.
fn matching(folder: &Folder, keys: &mut Vec<String>) -> BTreeSet<u32> {
    let all = folder.uids();
    let last = all.last().copied().unwrap_or(0);
    let by = |is: &dyn Fn(&Mail) -> bool| -> BTreeSet<u32> {
        let found = folder.mails.iter().filter(|mail| is(mail));
        found.map(|mail| mail.uid).collect()
    };
    let key = keys.pop().unwrap();
    let mut value = || keys.pop().unwrap().to_lowercase();
    let has = |mail: &Mail, text: &str| {
        String::from_utf8_lossy(&mail.raw)
            .to_lowercase()
            .contains(text)
    };
    let in_field = |mail: &Mail, field: &str, text: &str| {
        String::from_utf8_lossy(&content(&mail.raw, "HEADER"))
            .to_lowercase()
            .lines()
            .any(|line| {
                line.strip_prefix(field)
                    .is_some_and(|line| line.contains(text))
            })
    };
    let flagged = |flag: &str, yes: bool| by(&|mail| mail.flags.contains(flag) == yes);
    match key.as_str() {
        "ALL" => all.into_iter().collect(),
        "UID" => pick(&value(), last, &all).into_iter().collect(),
        "HEADER" => {
            let (field, text) = (value() + ":", value());
            by(&|mail| in_field(mail, &field, &text))
        }
        "TEXT" => {
            let text = value();
            by(&|mail| has(mail, &text))
        }
        "SUBJECT" | "FROM" | "TO" | "CC" => {
            let text = value();
            let field = key.to_lowercase() + ":";
            by(&|mail| in_field(mail, &field, &text))
        }
        "SEEN" => flagged("\\Seen", true),
        "UNSEEN" => flagged("\\Seen", false),
        "FLAGGED" => flagged("\\Flagged", true),
        "UNFLAGGED" => flagged("\\Flagged", false),
        "X-GM-MSGID" => {
            let id: u64 = value().parse().unwrap();
            by(&|mail| mail.gmail.is_some_and(|(own, _)| own == id))
        }
        "X-GM-LABELS" => {
            let label = value();
            let has = |mail: &Mail| words(&mail.labels.to_lowercase()).contains(&label);
            by(&has)
        }
        "LARGER" => {
            let size: usize = value().parse().unwrap();
            by(&|mail| mail.raw.len() > size)
        }
        "SINCE" | "BEFORE" => {
            let day = sortable(&value());
            let since = key == "SINCE";
            by(&|mail| (sortable(&mail.received) >= day) == since)
        }
        "NOT" => {
            let without = matching(folder, keys);
            by(&|mail| !without.contains(&mail.uid))
        }
        "OR" => {
            let one = matching(folder, keys);
            one.union(&matching(folder, keys)).copied().collect()
        }
        places => {
            let count = u32::try_from(all.len()).unwrap();
            let places = pick(places, count, &(1..=count).collect::<Vec<_>>());
            places
                .iter()
                .map(|place| all[*place as usize - 1])
                .collect()
        }
    }
}

/// The day of a date such as `01-Mar-2026`, so that later ones are larger.
fn sortable(date: &str) -> (String, usize, String) {
    let day = date.trim_matches('"').split(' ').next().unwrap();
    let mut parts = day.split('-');
    let number = format!("{:0>2}", parts.next().unwrap());
    let month = parts.next().unwrap().to_lowercase();
    let months = "janfebmaraprmayjunjulaugsepoctnovdec";
    let month = months.find(&month).unwrap();
    (parts.next().unwrap().to_owned(), month, number)
}

fn joined(flags: &BTreeSet<String>) -> String {
    flags.iter().cloned().collect::<Vec<_>>().join(" ")
}

fn status(name: &str, folder: &Folder) -> String {
    let unseen = folder
        .mails
        .iter()
        .filter(|mail| !mail.flags.contains("\\Seen"))
        .count();
    format!(
        "* STATUS \"{name}\" (MESSAGES {} UNSEEN {unseen} UIDNEXT {} UIDVALIDITY {} HIGHESTMODSEQ {})\r\n",
        folder.mails.len(),
        folder.next,
        folder.validity,
        folder.modseq
    )
}

/// Those of `all` in a set in which `*` is `last`.
fn pick(set: &str, last: u32, all: &[u32]) -> Vec<u32> {
    let number = |text: &str| {
        if text == "*" {
            last
        } else {
            text.parse().unwrap()
        }
    };
    let mut found = BTreeSet::new();
    for part in set.split(',') {
        let (first, end) = part.split_once(':').unwrap_or((part, part));
        let (first, end) = (number(first), number(end));
        let range = first.min(end)..=first.max(end);
        found.extend(all.iter().copied().filter(|uid| range.contains(uid)));
    }
    found.into_iter().collect()
}

fn content(raw: &[u8], section: &str) -> Vec<u8> {
    let end = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map_or(raw.len(), |at| at + 4);
    if let Some(fields) = section.strip_prefix("HEADER.FIELDS (") {
        let wanted: Vec<&str> = fields.trim_end_matches(')').split(' ').collect();
        let header = String::from_utf8_lossy(&raw[..end]).into_owned();
        let mut kept = String::new();
        for line in header.split_inclusive("\r\n") {
            let name = line.split(':').next().unwrap().to_ascii_uppercase();
            if wanted.contains(&name.as_str()) {
                kept.push_str(line);
            }
        }
        return (kept + "\r\n").into_bytes();
    }
    match section {
        "" => raw.to_vec(),
        "HEADER" => raw[..end].to_vec(),
        "1" => raw[end..].to_vec(),
        "1.MIME" => b"Content-Type: text/plain\r\n\r\n".to_vec(),
        _ => Vec::new(),
    }
}

fn portion<'a>(after: &str, content: &'a [u8]) -> (String, &'a [u8]) {
    let Some(range) = after.strip_prefix('<') else {
        return (String::new(), content);
    };
    let (from, count) = range.split('>').next().unwrap().split_once('.').unwrap();
    let from: usize = from.parse().unwrap();
    let count: usize = count.parse().unwrap();
    let start = from.min(content.len());
    let end = (start + count).min(content.len());
    (format!("<{from}>"), &content[start..end])
}

/// Splits a part of a command into tokens. A bracketed list is one token.
fn split(part: &[u8], tokens: &mut Vec<Token>, depth: &mut usize) {
    let mut current: Option<Vec<u8>> = None;
    let mut quoted = false;
    let mut bytes = part.iter().copied();
    while let Some(byte) = bytes.next() {
        if quoted {
            match byte {
                b'"' => {
                    quoted = false;
                    if *depth == 0 {
                        tokens.push(Token(current.take().unwrap_or_default()));
                    } else {
                        // What is in a list is read once more, and there it matters.
                        current.get_or_insert_default().push(byte);
                    }
                }
                b'\\' => {
                    let current = current.get_or_insert_default();
                    if *depth > 0 {
                        current.push(byte);
                    }
                    current.push(bytes.next().unwrap());
                }
                _ => current.get_or_insert_default().push(byte),
            }
            continue;
        }
        match byte {
            b'"' => {
                quoted = true;
                let current = current.get_or_insert_default();
                if *depth > 0 {
                    current.push(byte);
                }
            }
            b' ' if *depth == 0 => tokens.extend(current.take().map(Token)),
            _ => {
                if byte == b'(' {
                    *depth += 1;
                } else if byte == b')' {
                    *depth -= 1;
                }
                current.get_or_insert_default().push(byte);
            }
        }
    }
    tokens.extend(current.take().map(Token));
}
