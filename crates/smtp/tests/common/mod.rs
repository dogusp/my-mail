//! A mail server that follows a script: it can refuse, lie, wait, and hang up after any byte. It
//! speaks over any stream, so the crate's own tests run it in memory and `tests/server.rs` behind
//! real TLS.

#![allow(dead_code, reason = "each test program uses a part of it")]
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a client that breaks the protocol fails the test"
)]

use std::fmt::Write as _;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::sleep;

pub(crate) const USER: &str = "ann@example.org";
pub(crate) const PASSWORD: &str = "correct horse";
pub(crate) const FEATURES: &[&str] = &["PIPELINING", "SIZE 1000000", "8BITMIME", "AUTH PLAIN"];
/// The names of two moments that are no commands, for [`Script::on`].
pub(crate) const GREETING: &str = "(greeting)";
pub(crate) const MESSAGE: &str = "(message)";

/// What the server does at a moment, instead of the ordinary.
#[derive(Clone, Debug)]
pub(crate) enum Act {
    /// These bytes, exactly.
    Say(&'static str),
    /// The ordinary answer, after a time.
    Late(Duration),
    /// Nothing, for ever.
    Silent,
    /// These bytes, then it hangs up.
    Leave(&'static str),
    /// The same, after a time.
    LeaveLate(Duration, &'static str),
}

#[derive(Clone, Debug)]
pub(crate) struct Script {
    pub(crate) features: Vec<&'static str>,
    /// Where it differs from an ordinary server: the start of a command, how many like it to let
    /// pass first, and what to do then.
    pub(crate) on: Vec<(&'static str, usize, Act)>,
    /// What it does when it has this many bytes of the message.
    pub(crate) in_message: Option<(usize, Act)>,
    /// It hangs up after it has heard, or said, so many bytes.
    pub(crate) hears: usize,
    pub(crate) says: usize,
    /// How many commands that do not belong to a message it allows, counted as Exim does
    /// (`smtp_accept_max_nonmail`, 10 unless configured): one `RSET` and one `EHLO` for each message
    /// are free, `NOOP` never is, and the count is for the whole connection.
    pub(crate) most_nonmail: Option<usize>,
}

impl Default for Script {
    fn default() -> Self {
        Self {
            features: FEATURES.to_vec(),
            on: Vec::new(),
            in_message: None,
            hears: usize::MAX,
            says: usize::MAX,
            most_nonmail: None,
        }
    }
}

impl Script {
    pub(crate) fn on(mut self, moment: &'static str, act: Act) -> Self {
        self.on.push((moment, 0, act));
        self
    }

    pub(crate) fn features(mut self, features: &[&'static str]) -> Self {
        self.features = features.to_vec();
        self
    }
}

/// A message the server is responsible for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Taken {
    pub(crate) from: String,
    pub(crate) to: Vec<String>,
    pub(crate) message: Vec<u8>,
}

/// What happened, as the server knows it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Seen {
    pub(crate) heard: Vec<u8>,
    pub(crate) said: usize,
    /// How much it had said when it had the whole message.
    pub(crate) said_before_verdict: Option<usize>,
    pub(crate) commands: Vec<String>,
    pub(crate) taken: Vec<Taken>,
    pub(crate) signed_in: bool,
}

#[derive(Clone, Default)]
pub(crate) struct Notes(Arc<Mutex<Seen>>);

impl Notes {
    pub(crate) fn get(&self) -> MutexGuard<'_, Seen> {
        self.0.lock().unwrap()
    }
}

/// Why a conversation ended.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum End {
    HungUp,
    StartTls,
}

pub(crate) struct Talk<S> {
    pub(crate) stream: S,
    script: Script,
    notes: Notes,
    unread: Vec<u8>,
    from: Option<String>,
    to: Vec<String>,
    nonmail: usize,
    free: Vec<&'static str>,
}

impl<S: AsyncRead + AsyncWrite + Unpin> Talk<S> {
    pub(crate) fn new(stream: S, script: Script, notes: Notes) -> Self {
        Self {
            stream,
            script,
            notes,
            unread: Vec::new(),
            from: None,
            to: Vec::new(),
            nonmail: 0,
            free: vec!["RSET", "EHLO", "STARTTLS", "AUTH"],
        }
    }

    /// Talks until one side hangs up or TLS begins. After TLS there is no greeting.
    pub(crate) async fn run(&mut self, greets: bool) -> End {
        if greets
            && self
                .answer(GREETING, "220 mail.example.org ready\r\n")
                .await
                .is_none()
        {
            return End::HungUp;
        }
        loop {
            match self.turn().await {
                Some(false) => {}
                Some(true) => return End::StartTls,
                None => return End::HungUp,
            }
        }
    }

    async fn turn(&mut self) -> Option<bool> {
        let line = self.line().await?;
        let name = line.split([' ', ':']).next().unwrap().to_owned();
        // Nothing of a sign-in is kept in the list, so that tests can print it.
        self.notes.get().commands.push(if name == "AUTH" {
            line.split(' ').take(2).collect::<Vec<_>>().join(" ")
        } else {
            line.clone()
        });
        if let Some(most) = self.script.most_nonmail
            && !["MAIL", "RCPT", "DATA", "QUIT"].contains(&name.as_str())
        {
            match self.free.iter().position(|free| *free == name) {
                Some(at) => drop(self.free.remove(at)),
                None => self.nonmail += 1,
            }
            if self.nonmail > most {
                self.say("554 Too many nonmail commands\r\n").await?;
                let _ = self.stream.shutdown().await;
                return None;
            }
        }
        match name.as_str() {
            "EHLO" => {
                let mut answer = "250-mail.example.org greets you\r\n".to_owned();
                for feature in &self.script.features {
                    let _ = write!(answer, "250-{feature}\r\n");
                }
                answer.push_str("250 ENHANCEDSTATUSCODES\r\n");
                self.answer("EHLO", &answer).await?;
            }
            "STARTTLS" => {
                self.answer("STARTTLS", "220 go\r\n").await?;
                return Some(true);
            }
            "AUTH" => self.auth(&line).await?,
            "MAIL" => {
                assert!(self.from.is_none(), "MAIL twice");
                let ok = self.answer(&line, "250 2.1.0 ok\r\n").await?;
                if ok {
                    self.from = Some(path(&line));
                    self.to.clear();
                }
            }
            "RCPT" => {
                let ordinary = if self.from.is_some() {
                    "250 2.1.5 ok\r\n"
                } else {
                    "503 5.5.1 who from?\r\n"
                };
                if self.answer(&line, ordinary).await? && self.from.is_some() {
                    self.to.push(path(&line));
                }
            }
            "DATA" => {
                assert!(!self.to.is_empty(), "DATA without a recipient");
                if self.answer("DATA", "354 go\r\n").await? {
                    self.message().await?;
                }
            }
            "RSET" => {
                self.from = None;
                self.answer("RSET", "250 2.0.0 ok\r\n").await?;
            }
            "NOOP" => {
                self.answer("NOOP", "250 2.0.0 ok\r\n").await?;
            }
            "QUIT" => {
                self.answer("QUIT", "221 2.0.0 bye\r\n").await?;
                return None;
            }
            other => panic!("a command nobody knows: {other}"),
        }
        Some(false)
    }

    async fn message(&mut self) -> Option<()> {
        if let Some((after, act)) = self.script.in_message.clone() {
            while self.unread.len() < after {
                self.hear().await?;
            }
            self.act(act, "").await?;
        }
        // The next message begins behind this one, taken or not.
        self.free = vec!["RSET", "EHLO", "STARTTLS"];
        let mut searched = 0;
        let end = loop {
            // The line end of `DATA` counts as the one before the first line.
            if self.unread.starts_with(b".\r\n") {
                break 3;
            }
            let from = usize::saturating_sub(searched, 4);
            let found = self.unread[from..]
                .windows(5)
                .position(|w| w == b"\r\n.\r\n");
            if let Some(at) = found {
                break from + at + 5;
            }
            searched = self.unread.len();
            self.hear().await?;
        };
        let wire: Vec<u8> = self.unread.drain(..end).collect();
        let message = wire[..end - 3]
            .split_inclusive(|b| *b == b'\n')
            .flat_map(|line| line.strip_prefix(b".").unwrap_or(line).to_vec())
            .collect();
        let taken = Taken {
            from: self.from.take().unwrap(),
            to: std::mem::take(&mut self.to),
            message,
        };
        let ordinary = "250 2.0.0 queued as 4711\r\n";
        // It decides first and answers then, as real servers do.
        let refuses = matches!(
            self.planned(MESSAGE, false),
            Some(Act::Say(text) | Act::Leave(text)) if text.starts_with(['4', '5'])
        );
        {
            let mut seen = self.notes.get();
            seen.said_before_verdict = Some(seen.said);
            if !refuses {
                seen.taken.push(taken);
            }
        }
        self.answer(MESSAGE, ordinary).await.map(drop)
    }

    async fn auth(&mut self, line: &str) -> Option<()> {
        let mut words = line.split(' ').skip(1);
        let mechanism = words.next().unwrap();
        let mut first = words.next().map(|w| BASE64.decode(w).unwrap());
        if let Some((_, _, act)) = self.script.on.iter().find(|(m, _, _)| *m == "AUTH") {
            let act = act.clone();
            self.act(act, "").await?;
            // Whatever comes then is answered with a no.
            self.line().await?;
            return self.say("535 5.7.8 no\r\n").await;
        }
        if first.is_none() && mechanism != "LOGIN" {
            first = Some(self.ask(b"").await?);
        }
        let good = match mechanism {
            "PLAIN" => first.unwrap() == format!("\0{USER}\0{PASSWORD}").as_bytes(),
            "LOGIN" => {
                // One question in base64, one in plain words: both exist.
                let user = self.ask(b"Username:").await?;
                self.say("334 Password:\r\n").await?;
                let password = BASE64.decode(self.line().await?).unwrap();
                user == USER.as_bytes() && password == PASSWORD.as_bytes()
            }
            "SCRAM-SHA-256" => self.scram(&first.unwrap()).await?,
            "OAUTHBEARER" | "XOAUTH2" => {
                let text = String::from_utf8(first.unwrap()).unwrap();
                let good = text.contains("auth=Bearer good");
                if !good {
                    let closing = self.ask(br#"{"status":"invalid_token"}"#).await?;
                    let expected: &[u8] = if mechanism == "XOAUTH2" { b"" } else { b"\x01" };
                    assert_eq!(closing, expected);
                }
                good
            }
            other => panic!("not offered: {other}"),
        };
        self.notes.get().signed_in = good;
        self.say(if good {
            "235 2.7.0 welcome\r\n"
        } else {
            "535 5.7.8 not you, ann@example.org\r\n"
        })
        .await
    }

    async fn ask(&mut self, question: &[u8]) -> Option<Vec<u8>> {
        let question = format!("334 {}\r\n", BASE64.encode(question));
        self.say(&question).await?;
        Some(BASE64.decode(self.line().await?).unwrap())
    }

    /// The server's side of RFC 5802 with SHA-256.
    async fn scram(&mut self, first: &[u8]) -> Option<bool> {
        let mac = |key: &[u8], text: &[u8]| {
            let mac = Hmac::<Sha256>::new_from_slice(key).unwrap();
            mac.chain_update(text).finalize().into_bytes()
        };
        let bare = std::str::from_utf8(first)
            .unwrap()
            .strip_prefix("n,,")
            .unwrap();
        let nonce = format!("{}server", bare.split_once(",r=").unwrap().1);
        let salt = b"salt";
        let server_first = format!("r={nonce},s={},i=4096", BASE64.encode(salt));
        let last = self.ask(server_first.as_bytes()).await?;
        let last = String::from_utf8(last).unwrap();
        let (without_proof, proof) = last.split_once(",p=").unwrap();
        assert_eq!(without_proof, format!("c=biws,r={nonce}"));
        let signed = format!("{bare},{server_first},{without_proof}");
        let mut salted = [0; 32];
        pbkdf2::pbkdf2_hmac::<Sha256>(PASSWORD.as_bytes(), salt, 4096, &mut salted);
        let key = mac(&salted, b"Client Key");
        let signature = mac(&Sha256::digest(key), signed.as_bytes());
        let expected: Vec<u8> = key.iter().zip(signature).map(|(k, s)| k ^ s).collect();
        if BASE64.decode(proof).unwrap() != expected {
            return Some(false);
        }
        let server_key = mac(&salted, b"Server Key");
        let signature = BASE64.encode(mac(&server_key, signed.as_bytes()));
        assert_eq!(self.ask(format!("v={signature}").as_bytes()).await?, b"");
        Some(true)
    }

    /// What the script plans for this moment.
    fn planned(&mut self, moment: &str, uses: bool) -> Option<Act> {
        let (_, pass, act) = self
            .script
            .on
            .iter_mut()
            .find(|(start, _, _)| moment.starts_with(start))?;
        if *pass > 0 {
            if uses {
                *pass -= 1;
            }
            return None;
        }
        Some(act.clone())
    }

    /// Answers; says whether it was a yes.
    async fn answer(&mut self, moment: &str, ordinary: &str) -> Option<bool> {
        match self.planned(moment, true) {
            Some(act) => self.act(act, ordinary).await,
            None => self.act(Act::Late(Duration::ZERO), ordinary).await,
        }
    }

    async fn act(&mut self, act: Act, ordinary: &str) -> Option<bool> {
        let said = match act {
            Act::Say(text) => text,
            Act::Late(time) => {
                if !time.is_zero() {
                    sleep(time).await;
                }
                ordinary
            }
            Act::Silent => std::future::pending().await,
            Act::Leave(text) | Act::LeaveLate(_, text) => {
                if let Act::LeaveLate(time, _) = act {
                    sleep(time).await;
                }
                self.say(text).await?;
                let _ = self.stream.shutdown().await;
                return None;
            }
        };
        self.say(said).await?;
        Some(said.starts_with(['2', '3']))
    }

    pub(crate) async fn say(&mut self, text: &str) -> Option<()> {
        let left = self.script.says - self.notes.get().said;
        let text = text.as_bytes();
        let part = &text[..text.len().min(left)];
        self.stream.write_all(part).await.ok()?;
        self.stream.flush().await.ok()?;
        self.notes.get().said += part.len();
        if part.len() < text.len() {
            let _ = self.stream.shutdown().await;
            return None;
        }
        Some(())
    }

    async fn hear(&mut self) -> Option<()> {
        let left = self.script.hears - self.notes.get().heard.len();
        let mut space = vec![0; left.min(64 * 1024)];
        // Nothing fits any more: it hangs up.
        if space.is_empty() {
            let _ = self.stream.shutdown().await;
            return None;
        }
        let read = self.stream.read(&mut space).await.ok()?;
        if read == 0 {
            return None;
        }
        self.unread.extend_from_slice(&space[..read]);
        self.notes.get().heard.extend_from_slice(&space[..read]);
        Some(())
    }

    async fn line(&mut self) -> Option<String> {
        loop {
            if let Some(end) = self.unread.windows(2).position(|w| w == b"\r\n") {
                let line: Vec<u8> = self.unread.drain(..end + 2).collect();
                return Some(String::from_utf8(line[..end].to_vec()).unwrap());
            }
            self.hear().await?;
        }
    }
}

/// The address in `MAIL FROM:<…>` or `RCPT TO:<…>`.
fn path(line: &str) -> String {
    let (_, rest) = line.split_once('<').unwrap();
    rest.rsplit_once('>').unwrap().0.to_owned()
}
