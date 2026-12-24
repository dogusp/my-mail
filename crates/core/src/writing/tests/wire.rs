//! Between my-mail and the servers of [`super::office`]: every connection goes through here, command by command, so that
//! something can happen right before one arrives or right after it was answered, and so that a command or its answer can be
//! lost, refused, held or late. What happens is the [`Listener`]'s to say; here is only how a conversation is cut into commands.
//!
//! A command to the mailbox is taken as a whole, with what it carries, before it goes on. A message to the outgoing server goes
//! on as it comes, but for its last bytes: whoever ended before the end of it was said has not said it.

use std::io;

use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};

/// What a command is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Spot {
    /// The sender of a message (`MAIL`).
    Sender,
    /// One of its recipients (`RCPT`).
    Recipient,
    /// It is announced (`DATA`).
    Data,
    /// Some of it came.
    Inside,
    /// Its end: from here on it may have been sent.
    End,
    /// A draft is put where there was none of ours.
    Make,
    /// One is put where there was one.
    Write,
    /// A copy is put into Sent.
    Copy,
    /// A draft is taken away.
    Bin,
    /// The mailbox is looked at.
    Look,
    Other,
}

/// A command that came.
#[derive(Debug, Clone)]
pub(super) struct Asked {
    pub(super) spot: Spot,
    /// As it is written down: without what it carries and without what signs in.
    pub(super) line: String,
    /// The folder it is about.
    pub(super) folder: Option<String>,
    /// The number of the message it is about.
    pub(super) uid: Option<u32>,
    /// The message it carries.
    pub(super) message: Vec<u8>,
}

/// What becomes of a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Fate {
    /// It is done and answered.
    Goes,
    /// It is done, and the connection ends before the answer.
    Lost,
    /// It is not done, and the connection ends.
    NotDone,
    /// The connection ends, and it is done some time later.
    Late,
    /// It is not done, and answered with these words.
    Refused(&'static str),
}

/// Who says what happens.
pub(super) trait Listener: Clone + Send + Sync + 'static {
    /// What a command to the mailbox is about.
    fn spot(&self, command: &str, folder: Option<&str>) -> Spot;

    /// A command came. It goes on once this is over.
    fn asked(&self, asked: &Asked) -> impl Future<Output = Fate> + Send;

    /// It is over; `is_told` says whether my-mail gets the answer. It does once this is over.
    fn answered(&self, asked: &Asked, is_told: bool) -> impl Future<Output = ()> + Send;

    /// Waits until what is late arrives.
    fn arrives(&self) -> impl Future<Output = ()> + Send;
}

/// The conversation is over.
struct Over;

impl From<io::Error> for Over {
    fn from(_: io::Error) -> Self {
        Self
    }
}

/// One end of a conversation, and what came from there and was not read yet.
struct Door<S> {
    stream: S,
    unread: Vec<u8>,
}

impl<S: AsyncRead + AsyncWrite + Unpin> Door<S> {
    const fn new(stream: S) -> Self {
        Self {
            stream,
            unread: Vec::new(),
        }
    }

    /// Waits for more. It can be given up without a loss.
    async fn more(&mut self) -> Result<(), Over> {
        if self.stream.read_buf(&mut self.unread).await? == 0 {
            return Err(Over);
        }
        Ok(())
    }

    async fn take(&mut self, count: usize) -> Result<Vec<u8>, Over> {
        while self.unread.len() < count {
            self.more().await?;
        }
        Ok(self.unread.drain(..count).collect())
    }

    /// A line with its end.
    async fn line(&mut self) -> Result<Vec<u8>, Over> {
        loop {
            if let Some(end) = self.unread.windows(2).position(|two| two == b"\r\n") {
                return Ok(self.unread.drain(..end + 2).collect());
            }
            self.more().await?;
        }
    }

    async fn say(&mut self, words: &[u8]) -> Result<(), Over> {
        self.stream.write_all(words).await?;
        Ok(self.stream.flush().await?)
    }

    /// What was said last arrives also where something was left unread.
    async fn close(mut self) {
        let _ = self.stream.shutdown().await;
    }
}

// ----- The mailbox (IMAP) -----

/// How many bytes stand behind a line that ends with `{…}`, and whether they come without being waited for.
fn announced(line: &[u8]) -> Option<(usize, bool)> {
    let line = line.strip_suffix(b"\r\n")?.strip_suffix(b"}")?;
    let open = line.iter().rposition(|byte| *byte == b'{')?;
    let count = std::str::from_utf8(&line[open + 1..]).ok()?;
    match count.strip_suffix('+') {
        Some(count) => Some((count.parse().ok()?, true)),
        None => Some((count.parse().ok()?, false)),
    }
}

/// The words of a command, a quoted one as one.
fn words(line: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut is_quoted = false;
    for letter in line.trim_end().chars() {
        match letter {
            '"' => is_quoted = !is_quoted,
            ' ' if !is_quoted => words.push(String::new()),
            _ => words.last_mut().unwrap().push(letter),
        }
    }
    words
}

/// A command to the mailbox: its lines, and what each carries.
struct Command {
    tag: String,
    pieces: Vec<(Vec<u8>, Vec<u8>)>,
}

impl Command {
    async fn hear<S: AsyncRead + AsyncWrite + Unpin>(client: &mut Door<S>) -> Result<Self, Over> {
        let mut pieces = Vec::new();
        loop {
            let line = client.line().await?;
            let Some((count, is_pushed)) = announced(&line) else {
                pieces.push((line, Vec::new()));
                break;
            };
            if !is_pushed {
                client.say(b"+ go\r\n").await?;
            }
            let carried = client.take(count).await?;
            pieces.push((line, carried));
        }
        let first = String::from_utf8_lossy(&pieces[0].0).into_owned();
        let tag = first.split(' ').next().unwrap_or_default().to_owned();
        Ok(Self { tag, pieces })
    }

    fn asked(&self, open: &mut Option<String>, listener: &impl Listener) -> Asked {
        let text: Vec<_> = self
            .pieces
            .iter()
            .map(|(line, _)| String::from_utf8_lossy(line).trim_end().to_owned())
            .collect();
        let text = text.join(" ");
        let mut words = words(&text);
        words.remove(0);
        let mut name = words.first().map(|name| name.to_ascii_uppercase());
        if name.as_deref() == Some("UID") {
            words.remove(0);
            name = words.first().map(|name| name.to_ascii_uppercase());
        }
        let name = name.unwrap_or_default();
        if ["SELECT", "EXAMINE"].contains(&name.as_str()) {
            *open = words.get(1).cloned();
        }
        let folder = match name.as_str() {
            "APPEND" => words.get(1).cloned(),
            "REPLACE" => words.get(2).cloned(),
            _ => open.clone(),
        };
        let about = ["FETCH", "STORE", "MOVE", "REPLACE", "EXPUNGE"].contains(&name.as_str());
        let uid = words.get(1).filter(|_| about);
        let is_secret = ["LOGIN", "AUTHENTICATE"].contains(&name.as_str());
        let mut carried = self.pieces.iter().rev().map(|(_, carried)| carried);
        Asked {
            spot: listener.spot(&text.to_ascii_uppercase(), folder.as_deref()),
            line: if is_secret { name } else { text },
            folder,
            uid: uid.and_then(|uid| uid.parse().ok()),
            message: carried
                .find(|carried| !carried.is_empty())
                .cloned()
                .unwrap_or_default(),
        }
    }
}

/// A connection to the mailbox.
pub(super) async fn mailbox<C, S>(client: C, server: S, listener: impl Listener)
where
    C: AsyncRead + AsyncWrite + Unpin,
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (client, mut server) = (Door::new(client), Door::new(server));
    let _ = mailbox_talk(client, &mut server, listener).await;
    server.close().await;
}

async fn mailbox_talk<C, S>(
    mut client: Door<C>,
    server: &mut Door<S>,
    listener: impl Listener,
) -> Result<(), Over>
where
    C: AsyncRead + AsyncWrite + Unpin,
    S: AsyncRead + AsyncWrite + Unpin,
{
    let greeting = server.line().await?;
    client.say(&greeting).await?;
    let mut open = None;
    loop {
        let command = Command::hear(&mut client).await?;
        let asked = command.asked(&mut open, &listener);
        match listener.asked(&asked).await {
            Fate::Goes => {
                let mut said = Vec::new();
                let end = pass_on(&command, server, Some(&mut client), &mut said).await;
                listener.answered(&asked, end.is_ok()).await;
                client.say(&said).await?;
                end?;
            }
            Fate::Lost => {
                let _ = pass_on(&command, server, None::<&mut Door<C>>, &mut Vec::new()).await;
                listener.answered(&asked, false).await;
                return Err(Over);
            }
            Fate::NotDone => {
                listener.answered(&asked, false).await;
                return Err(Over);
            }
            Fate::Late => {
                client.close().await;
                listener.arrives().await;
                let _ = pass_on(&command, server, None::<&mut Door<C>>, &mut Vec::new()).await;
                listener.answered(&asked, false).await;
                return Err(Over);
            }
            Fate::Refused(why) => {
                listener.answered(&asked, true).await;
                let answer = format!("{} NO {why}\r\n", command.tag);
                client.say(answer.as_bytes()).await?;
            }
        }
    }
}

/// Lets the server do it; what it says is in `said`, but for what the client has to answer.
async fn pass_on<C, S>(
    command: &Command,
    server: &mut Door<S>,
    mut client: Option<&mut Door<C>>,
    said: &mut Vec<u8>,
) -> Result<(), Over>
where
    C: AsyncRead + AsyncWrite + Unpin,
    S: AsyncRead + AsyncWrite + Unpin,
{
    let last = [command.tag.as_bytes(), b" "].concat();
    for (line, carried) in &command.pieces {
        server.say(line).await?;
        if let Some((_, false)) = announced(line) {
            loop {
                let answer = server.line().await?;
                if answer.starts_with(b"+") {
                    break;
                }
                said.extend_from_slice(&answer);
                if answer.starts_with(&last) {
                    return Ok(());
                }
            }
        }
        server.say(carried).await?;
    }
    loop {
        let line = server.line().await?;
        if line.starts_with(b"+") {
            let client = client.as_mut().ok_or(Over)?;
            said.extend_from_slice(&line);
            client.say(&std::mem::take(said)).await?;
            let answer = client.line().await?;
            server.say(&answer).await?;
            continue;
        }
        let is_last = line.starts_with(&last);
        let carried = announced(&line);
        said.extend_from_slice(&line);
        if is_last {
            return Ok(());
        }
        if let Some((count, _)) = carried {
            let carried = server.take(count).await?;
            said.extend_from_slice(&carried);
        }
    }
}

// ----- The outgoing server (SMTP) -----

/// A connection to the outgoing server.
pub(super) async fn outgoing<C, S>(client: C, server: S, listener: impl Listener)
where
    C: AsyncRead + AsyncWrite + Unpin,
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (mut client, mut server) = (Some(Door::new(client)), Door::new(server));
    let _ = outgoing_talk(&mut client, &mut server, listener).await;
    if let Some(client) = client {
        client.close().await;
    }
    server.close().await;
}

/// All lines of an answer. What came of one that breaks off is in `said`.
async fn answer<S>(server: &mut Door<S>, said: &mut Vec<u8>) -> Result<(), Over>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    loop {
        let line = server.line().await?;
        said.extend_from_slice(&line);
        if line.get(3) != Some(&b'-') {
            return Ok(());
        }
    }
}

async fn outgoing_talk<C, S>(
    door: &mut Option<Door<C>>,
    server: &mut Door<S>,
    listener: impl Listener,
) -> Result<(), Over>
where
    C: AsyncRead + AsyncWrite + Unpin,
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut said = Vec::new();
    let end = answer(server, &mut said).await;
    door.as_mut().ok_or(Over)?.say(&said).await?;
    end?;
    loop {
        let client = door.as_mut().ok_or(Over)?;
        let line = client.line().await?;
        let text = String::from_utf8_lossy(&line).trim_end().to_owned();
        let name = text.split([' ', ':']).next().unwrap_or_default();
        let name = name.to_ascii_uppercase();
        let asked = Asked {
            spot: match name.as_str() {
                "MAIL" => Spot::Sender,
                "RCPT" => Spot::Recipient,
                "DATA" => Spot::Data,
                _ => Spot::Other,
            },
            line: if name == "AUTH" { name.clone() } else { text },
            folder: None,
            uid: None,
            message: Vec::new(),
        };
        let mut said = Vec::new();
        exchange(door, server, &listener, &asked, &line, &mut said).await?;
        if name == "AUTH" && said.starts_with(b"334") {
            let client = door.as_mut().ok_or(Over)?;
            let secret = client.line().await?;
            exchange(door, server, &listener, &asked, &secret, &mut Vec::new()).await?;
        }
        if name == "DATA" && said.starts_with(b"354") {
            message(door, server, &listener).await?;
        }
    }
}

/// One thing is said to the server and answered.
async fn exchange<C, S>(
    door: &mut Option<Door<C>>,
    server: &mut Door<S>,
    listener: &impl Listener,
    asked: &Asked,
    words: &[u8],
    said: &mut Vec<u8>,
) -> Result<(), Over>
where
    C: AsyncRead + AsyncWrite + Unpin,
    S: AsyncRead + AsyncWrite + Unpin,
{
    let fate = listener.asked(asked).await;
    if fate == Fate::Late {
        if let Some(client) = door.take() {
            client.close().await;
        }
        listener.arrives().await;
    }
    if fate == Fate::NotDone {
        listener.answered(asked, false).await;
        return Err(Over);
    }
    if let Fate::Refused(why) = fate {
        // The server does not hear of it, and the conversation with it is over: half a message is none.
        listener.answered(asked, true).await;
        let client = door.as_mut().ok_or(Over)?;
        client.say([why, "\r\n"].concat().as_bytes()).await?;
        return Err(Over);
    }
    let end = match server.say(words).await {
        Ok(()) => answer(server, said).await,
        Err(over) => Err(over),
    };
    let is_told = fate == Fate::Goes && end.is_ok();
    listener.answered(asked, is_told).await;
    if fate != Fate::Goes {
        return Err(Over);
    }
    door.as_mut().ok_or(Over)?.say(said).await?;
    end
}

/// Where a message ends that came so far, with the line that says so. There is none in the first `known` bytes.
fn end_of(message: &[u8], known: usize) -> Option<usize> {
    if message.starts_with(b".\r\n") {
        return Some(3);
    }
    let mut rest = message[known..].windows(5);
    let end = rest.position(|five| five == b"\r\n.\r\n");
    end.map(|at| known + at + 5)
}

/// The bytes of a message, up to the answer to its end.
async fn message<C, S>(
    door: &mut Option<Door<C>>,
    server: &mut Door<S>,
    listener: &impl Listener,
) -> Result<(), Over>
where
    C: AsyncRead + AsyncWrite + Unpin,
    S: AsyncRead + AsyncWrite + Unpin,
{
    let inside = Asked {
        spot: Spot::Inside,
        line: "(a message)".to_owned(),
        folder: None,
        uid: None,
        message: Vec::new(),
    };
    let mut gone = 0;
    let end = loop {
        let client = door.as_mut().ok_or(Over)?;
        let end = end_of(&client.unread, gone);
        // The last four may be the beginning of the end.
        let ready = end.map_or_else(
            || client.unread.len().saturating_sub(4),
            |end| end.saturating_sub(5),
        );
        if ready > gone {
            let is_first = gone == 0;
            server.say(&client.unread[gone..ready]).await?;
            gone = ready;
            if is_first {
                // Only to wait there: half a message has no answer that could be lost.
                listener.asked(&inside).await;
                listener.answered(&inside, true).await;
            }
        }
        if let Some(end) = end {
            break end;
        }
        tokio::select! {
            more = client.more() => more?,
            more = server.more() => {
                // It says no in the middle, or it is gone.
                let end = answer_or_end(server, more.is_err()).await;
                client.say(&end).await?;
                return Err(Over);
            }
        }
    };
    let client = door.as_mut().ok_or(Over)?;
    let whole: Vec<u8> = client.unread.drain(..end).collect();
    let lines = whole[..end - 3].split_inclusive(|byte| *byte == b'\n');
    let undotted: Vec<&[u8]> = lines
        .map(|line| line.strip_prefix(b".").unwrap_or(line))
        .collect();
    let asked = Asked {
        spot: Spot::End,
        line: "(the end of a message)".to_owned(),
        folder: None,
        uid: None,
        message: undotted.concat(),
    };
    exchange(
        door,
        server,
        listener,
        &asked,
        &whole[gone..],
        &mut Vec::new(),
    )
    .await
}

async fn answer_or_end<S>(server: &mut Door<S>, is_over: bool) -> Vec<u8>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut said = Vec::new();
    if !is_over {
        let _ = answer(server, &mut said).await;
    }
    said
}
