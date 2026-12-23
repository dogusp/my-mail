//! One connection to a server: greeting, encryption, signing in, and the running of commands.
//!
//! A [`Greeted`] server was verified and has said hello; [`Greeted::sign_in`] makes a [`Connection`]
//! of it. Both hold a [`SecureStream`], so neither can exist without encryption.
//!
//! **Cancelling:** every method can be cancelled by dropping its future. The connection is then in the
//! middle of a command: it is marked, every later call says [`ImapError::Interrupted`], and the pool
//! throws it away. If the command changed something, whether it was done is not known.

use std::fmt;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use my_mail_net::sasl::{Exchange, Mechanism};
use my_mail_net::{
    Credential, Host, NetError, Pace, PlainStream, Reach, SecureStream, TlsClient, Trust,
};
use secrecy::ExposeSecret;
use secrecy::zeroize::Zeroizing;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::{Instant, timeout};

use crate::capability::{Capabilities, Feature};
use crate::command::Command;
use crate::error::{ImapError, ServerReply};
use crate::idle::Hints;
use crate::lexer::Malformed;
use crate::mutf7::MailboxName;
use crate::response::{
    Code, ModSeq, Namespaces, ObjectId, PermanentFlags, Status, StatusLine, Untagged,
};
use crate::session::{Event, Outgoing, Session};
use crate::uids::{Uid, UidValidity};

/// How much is read from the network at once.
const READ_SIZE: usize = 64 * 1024;
/// How much of an upload goes at once: small enough for a slow line to take it before it counts as
/// silent.
const UPLOAD_SIZE: usize = 16 * 1024;
/// How long saying goodbye may take.
const GOODBYE: Duration = Duration::from_secs(5);

/// How a connection is encrypted. There is no way without.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Security {
    /// TLS from the first byte (port 993).
    Implicit,
    /// `STARTTLS` (port 143). A server that does not offer it, or refuses, is left.
    StartTls,
    /// None, for the tests' fake server on this computer.
    #[cfg(feature = "test-endpoints")]
    NoneForTests,
}

/// How long the client waits.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct Timeouts {
    /// The longest silence in the middle of a command.
    pub silence: Duration,
    /// The longest silence while the server works on many messages at once: copying, moving,
    /// searching, taking an upload.
    pub slow: Duration,
    /// The longest one command may take, however busy the server keeps the line.
    pub command: Duration,
}

impl Default for Timeouts {
    /// 60 s of silence, 3 min for slow work, 15 min for a command.
    fn default() -> Self {
        Self {
            silence: Duration::from_mins(1),
            slow: Duration::from_mins(3),
            command: Duration::from_mins(15),
        }
    }
}

impl Timeouts {
    /// The same with other limits.
    #[must_use]
    pub fn with(mut self, silence: Duration, slow: Duration, command: Duration) -> Self {
        (self.silence, self.slow, self.command) = (silence, slow, command);
        self
    }
}

/// Connections to a fake server inside a test's own process, in place of the network: only with these
/// does a paused clock work, and so a test that does not depend on how fast the machine is.
#[cfg(feature = "test-endpoints")]
#[derive(Clone)]
pub struct Pipes(std::sync::Arc<dyn Fn() -> tokio::io::DuplexStream + Send + Sync>);

#[cfg(feature = "test-endpoints")]
impl Pipes {
    /// `connect` gives the client's end of a new connection.
    pub fn new(connect: impl Fn() -> tokio::io::DuplexStream + Send + Sync + 'static) -> Self {
        Self(std::sync::Arc::new(connect))
    }
}

#[cfg(feature = "test-endpoints")]
impl fmt::Debug for Pipes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Pipes")
    }
}

/// Where a mailbox is and how it is reached.
#[derive(Debug, Clone)]
pub struct ImapServer {
    /// The server.
    pub host: Host,
    /// The port.
    pub port: u16,
    /// How the connection is encrypted.
    pub security: Security,
    /// Which addresses the name may lead to, now and at every later connection.
    pub reach: Reach,
    /// Whom to believe.
    pub trust: Trust,
    /// How long to wait.
    pub timeouts: Timeouts,
    /// With [`Security::NoneForTests`]: connections inside the process, in place of the host.
    #[cfg(feature = "test-endpoints")]
    pub pipes: Option<Pipes>,
}

impl ImapServer {
    /// A server the user named or my-mail knows, wherever its name leads, with the system's
    /// certificates and the ordinary waits. One that a stranger named needs [`Reach::Internet`].
    #[must_use]
    pub fn new(host: Host, port: u16, security: Security) -> Self {
        Self {
            host,
            port,
            security,
            reach: Reach::Anywhere,
            trust: Trust::System,
            timeouts: Timeouts::default(),
            #[cfg(feature = "test-endpoints")]
            pipes: None,
        }
    }
}

/// Bytes from the network that were not read yet.
#[derive(Default)]
struct Inbox {
    bytes: Vec<u8>,
    at: usize,
    /// How many bytes ever came.
    received: u64,
}

impl Inbox {
    fn unread(&self) -> &[u8] {
        &self.bytes[self.at..]
    }

    /// Reads more. Can be cancelled without losing anything.
    async fn fill(&mut self, stream: &mut (impl AsyncRead + Unpin)) -> io::Result<usize> {
        if self.at == self.bytes.len() {
            self.bytes.clear();
            self.at = 0;
        }
        self.bytes.reserve(READ_SIZE);
        let count = stream.read_buf(&mut self.bytes).await?;
        self.received += count as u64;
        Ok(count)
    }
}

/// Why a command has no result, and whether it had been given.
pub(crate) struct Failure {
    pub(crate) error: ImapError,
    /// Whether the last byte of the command may have left. Before that, the server cannot have done it.
    pub(crate) given: bool,
}

impl Failure {
    /// As the error of a command that changes something.
    pub(crate) fn of_change(self) -> ImapError {
        if self.given {
            ImapError::OutcomeUnknown(Arc::new(self.error))
        } else {
            self.error
        }
    }
}

/// What a command brought besides its result.
pub(crate) enum Incoming {
    Data(Untagged),
    /// A message whose description was too large.
    Skipped,
}

/// What comes with opening a folder and is no property of it.
pub(crate) enum Opened {
    /// Everything up to here belonged to the folder that was open before.
    Reset,
    Data(Untagged),
    /// Something too large to read.
    Skipped,
    /// The server's own limit was reached: what it told is not everything.
    Cut,
}

/// Where the server's own limit cut a command short (RFC 9738).
pub(crate) struct Cut {
    /// The lowest UID it looked at, if it said so.
    pub(crate) lowest: Option<Uid>,
}

pub(crate) fn cut_at(line: &StatusLine) -> Option<Cut> {
    match &line.code {
        Some(Code::MessageLimit { lowest, .. }) => Some(Cut { lowest: *lowest }),
        _ => None,
    }
}

/// Takes what a command asked for and gives back what it did not.
pub(crate) type Sink<'a> = &'a mut (dyn FnMut(Incoming) -> Option<Untagged> + Send);

/// The conversation over some stream: the few words before `STARTTLS` are led by the same code as
/// everything after.
struct Line<S> {
    stream: S,
    session: Session,
    inbox: Inbox,
    timeouts: Timeouts,
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send> Line<S> {
    fn new(stream: S, session: Session, timeouts: Timeouts) -> Self {
        Self {
            stream,
            session,
            inbox: Inbox::default(),
            timeouts,
        }
    }

    /// The next thing the server says, however long it takes. Can be cancelled without losing anything.
    async fn next(&mut self) -> Result<Event, ImapError> {
        loop {
            let unread = self.inbox.unread();
            if !unread.is_empty() {
                let (used, event) = self.session.take(unread)?;
                self.inbox.at += used;
                if let Some(event) = event {
                    return Ok(event);
                }
            }
            if self
                .inbox
                .fill(&mut self.stream)
                .await
                .map_err(ImapError::Broken)?
                == 0
            {
                return Err(ImapError::Closed(
                    self.session
                        .goodbye()
                        .map(|line| ServerReply::new("connection", line)),
                ));
            }
        }
    }

    /// Why a sign-in was refused. A server that has enough connections may say so in its goodbye and
    /// only then refuse, without a reason.
    fn refused_sign_in(&self, command: &'static str, line: &StatusLine) -> ImapError {
        let goodbye = self
            .session
            .goodbye()
            .map(|goodbye| ServerReply::new(command, goodbye))
            .filter(ServerReply::means_too_many_connections);
        match goodbye {
            Some(reply) if !matches!(line.code, Some(Code::Word(_))) => {
                ImapError::TooManyConnections(reply)
            }
            _ => ImapError::sign_in(command, line),
        }
    }

    async fn next_within(&mut self, silence: Duration, end: Instant) -> Result<Event, ImapError> {
        // The silence is measured from the last whole answer; a large literal gets the time again with
        // each portion.
        let mut received = self.inbox.received;
        loop {
            let limit = (Instant::now() + silence).min(end);
            tokio::select! {
                biased;
                event = self.next() => return event,
                () = tokio::time::sleep_until(limit) => {}
            }
            // `next` keeps what came, so whether bytes came is seen by the inbox.
            if self.inbox.received == received || Instant::now() >= end {
                return Err(ImapError::Timeout);
            }
            received = self.inbox.received;
        }
    }

    async fn write(&mut self, bytes: &[u8], silence: Duration) -> Result<(), ImapError> {
        for portion in bytes.chunks(READ_SIZE) {
            timeout(silence, self.stream.write_all(portion))
                .await
                .map_err(|_| ImapError::Timeout)?
                .map_err(ImapError::Broken)?;
        }
        timeout(silence, self.stream.flush())
            .await
            .map_err(|_| ImapError::Timeout)?
            .map_err(ImapError::Broken)
    }

    async fn upload(
        &mut self,
        size: u64,
        source: Option<&mut (dyn AsyncRead + Send + Unpin)>,
        silence: Duration,
    ) -> Result<(), ImapError> {
        let source = source.ok_or(ImapError::InvalidInput("nothing to upload"))?;
        let mut left = size;
        let mut buffer = vec![0; UPLOAD_SIZE];
        let mut pace = Pace::default();
        while left > 0 {
            let most = usize::try_from(left).map_or(UPLOAD_SIZE, |left| left.min(UPLOAD_SIZE));
            let count = source
                .read(&mut buffer[..most])
                .await
                .map_err(ImapError::Source)?;
            if count == 0 {
                return Err(ImapError::Source(io::ErrorKind::UnexpectedEof.into()));
            }
            if buffer[..count].contains(&0) {
                return Err(ImapError::InvalidInput("a message with a NUL in it"));
            }
            let began = Instant::now();
            self.write(&buffer[..count], silence).await?;
            pace.count(count, began.elapsed());
            if pace.is_too_slow() {
                return Err(ImapError::TooSlow);
            }
            left -= count as u64;
        }
        // One byte more means that the size given was wrong, and the message would be cut.
        if source
            .read(&mut buffer[..1])
            .await
            .map_err(ImapError::Source)?
            != 0
        {
            return Err(ImapError::Source(io::ErrorKind::InvalidData.into()));
        }
        Ok(())
    }

    /// Gives a command and passes on what it brings, up to its result.
    async fn exchange(
        &mut self,
        command: Command,
        mut source: Option<&mut (dyn AsyncRead + Send + Unpin)>,
        silence: Duration,
        sink: Sink<'_>,
    ) -> Result<StatusLine, Failure> {
        let mut end = Instant::now() + self.timeouts.command;
        tracing::trace!(command = command.name(), "a command");
        self.session.start(command);
        let mut given = false;
        loop {
            while let Some(outgoing) = self.session.outgoing() {
                let written = match outgoing {
                    Outgoing::Bytes { bytes, last } => {
                        given |= last;
                        self.write(&bytes, silence).await
                    }
                    Outgoing::Upload(size) => {
                        let sent = self.upload(size, source.take(), silence).await;
                        // Each portion had its own limit. A long upload over a slow line must not
                        // use up the time for the answer.
                        end = Instant::now() + self.timeouts.command;
                        sent
                    }
                };
                written.map_err(|error| Failure { error, given })?;
            }
            let event = self
                .next_within(silence, end)
                .await
                .map_err(|error| Failure { error, given })?;
            match event {
                Event::Data(data) => {
                    // What nobody takes is dropped here only before the sign-in; `Connection` notes it.
                    sink(Incoming::Data(data));
                }
                Event::Skipped => {
                    sink(Incoming::Skipped);
                }
                Event::Done(line) => return Ok(line),
                Event::GoOn | Event::Question(_) | Event::Greeting(_) => {}
            }
        }
    }

    async fn greeting(&mut self) -> Result<(), ImapError> {
        let end = Instant::now() + self.timeouts.command;
        let Event::Greeting(line) = self.next_within(self.timeouts.silence, end).await? else {
            return Err(ImapError::NotImap);
        };
        match line.status {
            Status::Ok => Ok(()),
            Status::Bye => {
                let reply = ServerReply::new("connection", &line);
                Err(if reply.means_too_many_connections() {
                    ImapError::TooManyConnections(reply)
                } else {
                    ImapError::Closed(Some(reply))
                })
            }
            // Signed in as nobody we named: an attacker's way around `STARTTLS`, or somebody else's
            // mailbox.
            _ => Err(ImapError::NotImap),
        }
    }

    async fn capabilities(&mut self) -> Result<Capabilities, ImapError> {
        if self.session.capabilities().is_none() {
            let line = self
                .exchange(
                    Command::new("CAPABILITY", false),
                    None,
                    self.timeouts.silence,
                    &mut |_| None,
                )
                .await
                .map_err(|failure| failure.error)?;
            if line.status != Status::Ok {
                return Err(ImapError::refused("CAPABILITY", &line));
            }
        }
        self.session
            .capabilities()
            .filter(|capabilities| capabilities.is_imap())
            .cloned()
            .ok_or(ImapError::NotImap)
    }
}

/// A verified server that said hello and waits for the sign-in.
pub struct Greeted {
    line: Line<SecureStream>,
    server: ImapServer,
    capabilities: Capabilities,
}

impl fmt::Debug for Greeted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Greeted")
    }
}

impl Greeted {
    /// Connects, with TLS from the first byte or after `STARTTLS`.
    ///
    /// # Errors
    ///
    /// [`ImapError::Net`] when there is no secure connection, [`ImapError::NotImap`] when no IMAP
    /// server answers, or [`ImapError::TooManyConnections`].
    pub async fn connect(server: &ImapServer, tls: &TlsClient) -> Result<Self, ImapError> {
        let stream = match server.security {
            Security::Implicit => {
                tls.connect(&server.host, server.port, &server.reach, server.trust)
                    .await?
            }
            Security::StartTls => {
                let plain = PlainStream::connect(&server.host, server.port, &server.reach).await?;
                return Self::after_starttls(server, tls, plain).await;
            }
            #[cfg(feature = "test-endpoints")]
            Security::NoneForTests => match &server.pipes {
                Some(pipes) => SecureStream::pipe((pipes.0)()),
                None => SecureStream::pretend(
                    PlainStream::connect(&server.host, server.port, &server.reach).await?,
                )?,
            },
        };
        Self::over(server, stream).await
    }

    /// Greets the server over a stream that is encrypted already.
    ///
    /// # Errors
    ///
    /// As [`Greeted::connect`].
    pub async fn over(server: &ImapServer, stream: SecureStream) -> Result<Self, ImapError> {
        let mut line = Line::new(stream, Session::new(), server.timeouts);
        line.greeting().await?;
        let capabilities = line.capabilities().await?;
        Ok(Self {
            line,
            server: server.clone(),
            capabilities,
        })
    }

    async fn after_starttls(
        server: &ImapServer,
        tls: &TlsClient,
        plain: PlainStream,
    ) -> Result<Self, ImapError> {
        let mut line = Line::new(plain, Session::new(), server.timeouts);
        line.greeting().await?;
        if !line.capabilities().await?.offers_starttls() {
            return Err(NetError::NoStartTls.into());
        }
        let answer = line
            .exchange(
                Command::new("STARTTLS", false),
                None,
                server.timeouts.silence,
                &mut |_| None,
            )
            .await
            .map_err(|failure| failure.error)?;
        if answer.status != Status::Ok {
            return Err(NetError::NoStartTls.into());
        }
        // Everything said so far could have been written by anybody on the way: a new session.
        let stream = tls
            .upgrade(line.stream, line.inbox.unread(), server.trust)
            .await?;
        let mut line = Line::new(stream, Session::after_starttls(), server.timeouts);
        let capabilities = line.capabilities().await?;
        Ok(Self {
            line,
            server: server.clone(),
            capabilities,
        })
    }

    /// What the server announced before the sign-in.
    #[must_use]
    pub fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    /// Signs in with the strongest method the server offers, once.
    ///
    /// # Errors
    ///
    /// [`ImapError::SignInRefused`]; do not repeat it with the same credential, because servers lock
    /// accounts. [`ImapError::NoMechanism`], [`ImapError::TooManyConnections`],
    /// [`ImapError::Unavailable`], or the connection's own errors.
    pub async fn sign_in(mut self, credential: &Credential) -> Result<Connection, ImapError> {
        let mechanism = Mechanism::choose(self.capabilities.mechanisms(), credential);
        self.line.session.forget_capabilities();
        match (mechanism, credential) {
            (Some(mechanism), _) => self.authenticate(mechanism, credential.clone()).await?,
            (None, Credential::Password { user, password })
                if !self.capabilities.login_disabled() =>
            {
                let command = Command::new("LOGIN", false)
                    .string(user.as_bytes())?
                    .string(password.expose_secret().as_bytes())?;
                let silence = self.line.timeouts.silence;
                let line = self
                    .line
                    .exchange(command, None, silence, &mut |_| None)
                    .await
                    .map_err(|failure| closed_at_sign_in(failure.error))?;
                if line.status != Status::Ok {
                    return Err(self.line.refused_sign_in("LOGIN", &line));
                }
            }
            _ => return Err(ImapError::NoMechanism),
        }
        let capabilities = self.line.capabilities().await.map_err(closed_at_sign_in)?;
        let mut connection = Connection {
            line: self.line,
            capabilities,
            open: None,
            hints: Hints::default(),
            broken: false,
            qresync: false,
            notifying: false,
            namespaces: None,
            message_limit: None,
            plain_list: false,
        };
        connection.enable().await.map_err(closed_at_sign_in)?;
        tracing::debug!(
            qresync = connection.qresync,
            condstore = connection.can(Feature::CondStore),
            "signed in"
        );
        Ok(connection)
    }

    async fn authenticate(
        &mut self,
        mechanism: Mechanism,
        credential: Credential,
    ) -> Result<(), ImapError> {
        let mut exchange = Exchange::new(
            mechanism,
            credential,
            self.server.host.clone(),
            self.server.port,
        )?;
        let mut first = exchange.initial();
        let mut command = Command::new("AUTHENTICATE", false)
            .word(mechanism.name())
            .interactive();
        if self.capabilities.can(Feature::SaslIr)
            && let Some(words) = first.take()
        {
            command = command.word(Zeroizing::new(BASE64.encode(words.as_slice())).as_str());
        }
        let line = &mut self.line;
        let silence = line.timeouts.silence;
        let end = Instant::now() + line.timeouts.command;
        line.session.start(command);
        while let Some(Outgoing::Bytes { bytes, .. }) = line.session.outgoing() {
            line.write(&bytes, silence).await?;
        }
        loop {
            match line
                .next_within(silence, end)
                .await
                .map_err(closed_at_sign_in)?
            {
                Event::Question(challenge) => {
                    // The question before our first words is empty.
                    let answer = if let Some(words) = first.take() {
                        words
                    } else {
                        let challenge = BASE64
                            .decode(challenge.trim_ascii())
                            .map_err(|_| my_mail_net::sasl::SaslError::Challenge("not base64"));
                        exchange.respond(&challenge?).await?
                    };
                    let mut text = Zeroizing::new(BASE64.encode(answer.as_slice()));
                    text.push_str("\r\n");
                    line.write(text.as_bytes(), silence).await?;
                }
                Event::Done(result) if result.status == Status::Ok => {
                    return Ok(exchange.finish()?);
                }
                Event::Done(result) => return Err(line.refused_sign_in("AUTHENTICATE", &result)),
                _ => {}
            }
        }
    }
}

/// Servers that have enough connections often close this one right after the sign-in.
fn closed_at_sign_in(error: ImapError) -> ImapError {
    match error {
        ImapError::Closed(Some(reply)) if reply.means_too_many_connections() => {
            ImapError::TooManyConnections(reply)
        }
        other => other,
    }
}

/// The folder that is open on a connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFolder {
    /// Its name.
    pub name: MailboxName,
    /// The generation of its UIDs.
    pub validity: UidValidity,
    /// How many messages it has.
    pub exists: u32,
    /// The UID the next message will get at least, when the server says so.
    pub uid_next: Option<Uid>,
    /// The number of its last change; `None` when the folder does not count changes.
    pub highest_modseq: Option<ModSeq>,
    /// The flags it keeps.
    pub permanent_flags: PermanentFlags,
    /// Whether it can only be read.
    pub read_only: bool,
    /// Its lasting id.
    pub mailbox_id: Option<ObjectId>,
}

/// A folder and the generation of the UIDs known of it. Every UID given to an operation is one of
/// this generation; if the server has another by now, nothing is done
/// ([`ImapError::Renumbered`]).
#[derive(Debug, Clone, Copy)]
pub struct FolderRef<'a> {
    /// The folder.
    pub name: &'a MailboxName,
    /// The generation.
    pub validity: UidValidity,
}

/// A signed-in connection. What it can do is in the methods of the modules: folders, reading,
/// changes, acting, adding, searching, waiting for news.
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent facts about one connection, not the states of a machine"
)]
pub struct Connection {
    line: Line<SecureStream>,
    capabilities: Capabilities,
    pub(crate) open: Option<OpenFolder>,
    pub(crate) hints: Hints,
    /// Set while a command runs. It stays set when the command was cancelled or failed.
    broken: bool,
    /// Whether changes and removals come with opening a folder.
    pub(crate) qresync: bool,
    /// Whether the server tells about all folders.
    pub(crate) notifying: bool,
    pub(crate) namespaces: Option<Namespaces>,
    /// The most messages in one command, as learned from a result.
    pub(crate) message_limit: Option<u64>,
    /// Whether the server refused the extended `LIST` it announced.
    pub(crate) plain_list: bool,
}

impl fmt::Debug for Connection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Connection(open: {:?})", self.open)
    }
}

impl Connection {
    /// What the server can do for a signed-in user.
    #[must_use]
    pub fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    /// Whether the server can do `feature`.
    #[must_use]
    pub fn can(&self, feature: Feature) -> bool {
        self.capabilities.can(feature)
    }

    /// Whether the connection can still be used: no command failed on it or was cancelled.
    #[must_use]
    pub fn is_usable(&self) -> bool {
        !self.broken
    }

    /// The folder that is open.
    #[must_use]
    pub fn open_folder(&self) -> Option<&OpenFolder> {
        self.open.as_ref()
    }

    /// What the server told about changes besides what it was asked, since this was last called.
    pub fn take_hints(&mut self) -> Hints {
        std::mem::take(&mut self.hints)
    }

    pub(crate) fn command(&self, name: &'static str) -> Command {
        Command::new(name, self.line.session.utf8())
    }

    pub(crate) fn utf8(&self) -> bool {
        self.line.session.utf8()
    }

    pub(crate) fn timeouts(&self) -> Timeouts {
        self.line.timeouts
    }

    /// The most messages one command names.
    pub(crate) fn batch(&self) -> u64 {
        const MOST: u64 = 500;
        self.message_limit
            .or(self.capabilities.message_limit())
            .unwrap_or(MOST)
            .clamp(1, MOST)
    }

    /// Runs a command; what it brings that `sink` does not take counts as news.
    pub(crate) async fn run(
        &mut self,
        command: Command,
        source: Option<&mut (dyn AsyncRead + Send + Unpin)>,
        silence: Duration,
        sink: Sink<'_>,
    ) -> Result<StatusLine, Failure> {
        if self.broken {
            return Err(Failure {
                error: ImapError::Interrupted,
                given: false,
            });
        }
        self.broken = true;
        let (open, hints, notify) = (&mut self.open, &mut self.hints, &mut self.notifying);
        let line = self
            .line
            .exchange(command, source, silence, &mut |incoming| {
                if let Some(data) = sink(incoming) {
                    note(open, hints, notify, data);
                }
                None
            })
            .await?;
        // A server that said goodbye closes the connection whatever the result was.
        self.broken = self.line.session.goodbye().is_some();
        if let Some(capabilities) = self.line.session.capabilities()
            && *capabilities != self.capabilities
        {
            self.capabilities = capabilities.clone();
        }
        if let Some(Code::MessageLimit { limit, .. }) = &line.code {
            self.message_limit = Some((*limit).max(1));
        }
        Ok(line)
    }

    /// Runs a command that only asks; anything but `OK` is an error.
    pub(crate) async fn ask(
        &mut self,
        command: Command,
        sink: Sink<'_>,
    ) -> Result<StatusLine, ImapError> {
        let silence = self.timeouts().silence;
        self.ask_slowly(command, silence, sink).await
    }

    pub(crate) async fn ask_slowly(
        &mut self,
        command: Command,
        silence: Duration,
        sink: Sink<'_>,
    ) -> Result<StatusLine, ImapError> {
        let name = command.name();
        let before = self.open.as_ref().map(|open| open.validity);
        let line = self
            .run(command, None, silence, sink)
            .await
            .map_err(|failure| failure.error)?;
        // An answer about UIDs that were given out anew meanwhile means nothing.
        if let (Some(before), Some(open)) = (before, &self.open)
            && open.validity != before
        {
            return Err(ImapError::Renumbered { now: open.validity });
        }
        if line.status == Status::Ok {
            Ok(line)
        } else {
            Err(ImapError::refused(name, &line))
        }
    }

    /// Runs a command that changes something. A result that never came is
    /// [`ImapError::OutcomeUnknown`].
    pub(crate) async fn change(&mut self, command: Command) -> Result<StatusLine, ImapError> {
        let name = command.name();
        let slow = self.timeouts().slow;
        let line = self
            .run(command, None, slow, &mut keep_nothing)
            .await
            .map_err(Failure::of_change)?;
        if line.status == Status::Ok {
            Ok(line)
        } else {
            Err(ImapError::refused(name, &line))
        }
    }

    /// Switches on what has to be switched on: changes with removals, and UTF-8.
    async fn enable(&mut self) -> Result<(), ImapError> {
        if !self.can(Feature::Enable) {
            return Ok(());
        }
        let mut command = self.command("ENABLE");
        let mut any = false;
        for (feature, name) in [
            (Feature::QResync, "QRESYNC"),
            (Feature::Utf8, "UTF8=ACCEPT"),
        ] {
            if self.can(feature) {
                command = command.word(name);
                any = true;
            }
        }
        if !any {
            return Ok(());
        }
        let mut qresync = false;
        let silence = self.timeouts().silence;
        let line = self
            .run(command, None, silence, &mut |incoming| match incoming {
                Incoming::Data(Untagged::Enabled(names)) => {
                    qresync |= names.iter().any(|name| name == "QRESYNC");
                    None
                }
                other => keep_nothing(other),
            })
            .await
            .map_err(|failure| failure.error)?;
        // Refused: the plainer ways do as well.
        self.qresync = qresync && line.status == Status::Ok;
        Ok(())
    }

    /// Asks nothing, so that the server and everything on the way sees that somebody is there.
    ///
    /// # Errors
    ///
    /// When the connection is dead.
    pub async fn keep_alive(&mut self) -> Result<(), ImapError> {
        let command = self.command("NOOP");
        let silence = self.timeouts().silence;
        let line = self
            .run(command, None, silence, &mut keep_nothing)
            .await
            .map_err(|failure| failure.error)?;
        if line.status == Status::Ok {
            Ok(())
        } else {
            Err(ImapError::refused("NOOP", &line))
        }
    }

    /// Whether the server still answers, found out within `limit`.
    pub(crate) async fn is_alive(&mut self, limit: Duration) -> bool {
        matches!(timeout(limit, self.keep_alive()).await, Ok(Ok(())))
    }

    /// Says goodbye and closes the connection. Nothing depends on it: a connection may as well be
    /// dropped.
    pub async fn close(mut self) {
        let command = self.command("LOGOUT");
        let goodbye = async {
            let _ = self.run(command, None, GOODBYE, &mut keep_nothing).await;
            let _ = self.line.stream.shutdown().await;
        };
        // Whatever goes wrong here, the connection is closed when it is dropped.
        let _ = timeout(GOODBYE, goodbye).await;
    }

    /// Opens a folder, for reading and changing. Opening never marks anything as read.
    ///
    /// # Errors
    ///
    /// [`ImapError::NotFound`], [`ImapError::NoUids`], or the connection's own errors.
    pub async fn open(&mut self, name: &MailboxName) -> Result<&OpenFolder, ImapError> {
        let mut command = self.command("SELECT").folder(name)?;
        if self.can(Feature::CondStore) && !self.qresync {
            command = command.word("(CONDSTORE)");
        }
        self.select(name, command, &mut |_| {}).await
    }

    /// Runs a `SELECT`. `extra` gets what comes for the new folder and is no property of it.
    pub(crate) async fn select(
        &mut self,
        name: &MailboxName,
        command: Command,
        extra: &mut (dyn FnMut(Opened) + Send),
    ) -> Result<&OpenFolder, ImapError> {
        let mut found = Opening::default();
        // Until the server says otherwise, no folder is open; also when this is cancelled.
        self.open = None;
        let silence = self.timeouts().slow;
        let line = self
            .ask_slowly(command, silence, &mut |incoming| {
                match incoming {
                    Incoming::Data(data) => found.take(data, extra),
                    Incoming::Skipped => extra(Opened::Skipped),
                }
                None
            })
            .await
            .map_err(|error| match error {
                // Without a code most servers mean that there is no such folder, but not all.
                ImapError::Refused(reply)
                    if reply.status() == Status::No && reply.code().is_none() =>
                {
                    ImapError::NotFound(reply)
                }
                other => other,
            })?;
        if cut_at(&line).is_some() {
            extra(Opened::Cut);
        }
        // Never taken for an empty folder: everything known of it would be removed.
        let exists = found.exists.ok_or(Malformed(
            "a folder was opened without its number of messages",
        ))?;
        let validity = found.validity.ok_or(ImapError::NoUids)?;
        // The old folder's news is not this one's.
        self.hints.forget_open_folder();
        Ok(self.open.insert(OpenFolder {
            name: name.clone(),
            validity,
            exists,
            uid_next: found.uid_next,
            highest_modseq: found.highest_modseq,
            permanent_flags: found.permanent_flags.unwrap_or(PermanentFlags {
                // RFC 3501: without a word about it, every flag can be changed for good.
                flags: found.flags,
                any_keyword: false,
            }),
            read_only: line.code == Some(Code::ReadOnly),
            mailbox_id: found.mailbox_id,
        }))
    }

    /// Makes sure that `folder` is open and still the one that is known.
    pub(crate) async fn at(&mut self, folder: FolderRef<'_>) -> Result<&OpenFolder, ImapError> {
        let is_open = self
            .open
            .as_ref()
            .is_some_and(|open| open.name == *folder.name && open.validity == folder.validity);
        if !is_open {
            self.open(folder.name).await?;
        }
        let open = self.open.as_ref().ok_or(ImapError::Interrupted)?;
        if open.validity == folder.validity {
            Ok(open)
        } else {
            Err(ImapError::Renumbered { now: open.validity })
        }
    }

    /// The same for a change.
    pub(crate) async fn at_for_change(&mut self, folder: FolderRef<'_>) -> Result<(), ImapError> {
        if self.at(folder).await?.read_only {
            Err(ImapError::ReadOnly)
        } else {
            Ok(())
        }
    }

    // What `idle` needs of the line.

    pub(crate) fn begin_interactive(&mut self, command: Command) -> Result<(), ImapError> {
        if self.broken {
            return Err(ImapError::Interrupted);
        }
        self.broken = true;
        self.line.session.start(command);
        Ok(())
    }

    pub(crate) fn end_interactive(&mut self) {
        self.broken = self.line.session.goodbye().is_some();
    }

    pub(crate) async fn write_outgoing(&mut self) -> Result<(), ImapError> {
        let silence = self.timeouts().silence;
        while let Some(Outgoing::Bytes { bytes, .. }) = self.line.session.outgoing() {
            self.line.write(&bytes, silence).await?;
        }
        Ok(())
    }

    pub(crate) async fn write_line(&mut self, bytes: &[u8]) -> Result<(), ImapError> {
        let silence = self.timeouts().silence;
        self.line.write(bytes, silence).await
    }

    pub(crate) async fn next_event(&mut self) -> Result<Event, ImapError> {
        self.line.next().await
    }

    pub(crate) fn note(&mut self, data: Untagged) {
        note(&mut self.open, &mut self.hints, &mut self.notifying, data);
    }
}

/// A sink for commands that ask for nothing.
pub(crate) fn keep_nothing(incoming: Incoming) -> Option<Untagged> {
    match incoming {
        Incoming::Data(data) => Some(data),
        Incoming::Skipped => None,
    }
}

/// Keeps the open folder's state right and remembers that something changed.
fn note(open: &mut Option<OpenFolder>, hints: &mut Hints, notify: &mut bool, data: Untagged) {
    match data {
        Untagged::Exists(count) => {
            if let Some(open) = open {
                hints.arrived |= count > open.exists;
                open.exists = count;
            }
        }
        Untagged::Expunge(_) => {
            hints.removed = true;
            if let Some(open) = open {
                open.exists = open.exists.saturating_sub(1);
            }
        }
        Untagged::Vanished { earlier, uids } => {
            hints.removed = true;
            if let Some(open) = open
                && !earlier
            {
                let count = u32::try_from(uids.len()).unwrap_or(u32::MAX);
                open.exists = open.exists.saturating_sub(count);
            }
        }
        Untagged::Fetch(message) => hints.flags |= message.flags.is_some(),
        Untagged::FolderStatus(name, status) => hints.note_folder(name, status),
        Untagged::List(_) => hints.folders_changed = true,
        Untagged::Status(line) => match line.code {
            Some(Code::NotificationOverflow) => {
                *notify = false;
                hints.everything = true;
            }
            Some(Code::UidValidity(Some(validity))) => {
                // The folder was numbered anew while it was open: the next use of the old numbers
                // must notice.
                if let Some(open) = open
                    && open.validity != validity
                {
                    open.validity = validity;
                    hints.everything = true;
                }
            }
            _ => {}
        },
        _ => {}
    }
}

/// What a `SELECT` says about the folder.
#[derive(Default)]
struct Opening {
    exists: Option<u32>,
    validity: Option<UidValidity>,
    uid_next: Option<Uid>,
    highest_modseq: Option<ModSeq>,
    flags: crate::response::Flags,
    permanent_flags: Option<PermanentFlags>,
    mailbox_id: Option<ObjectId>,
}

impl Opening {
    fn take(&mut self, data: Untagged, extra: &mut (dyn FnMut(Opened) + Send)) {
        match data {
            Untagged::Exists(count) => self.exists = Some(count),
            Untagged::Flags(flags) => self.flags = flags,
            Untagged::Status(line) => match line.code {
                Some(Code::UidValidity(validity)) => self.validity = validity,
                Some(Code::UidNext(next)) => self.uid_next = next,
                Some(Code::HighestModSeq(modseq)) => self.highest_modseq = modseq,
                Some(Code::NoModSeq) => self.highest_modseq = None,
                Some(Code::PermanentFlags(flags)) => self.permanent_flags = Some(flags),
                Some(Code::MailboxId(id)) => self.mailbox_id = Some(id),
                // What came before belongs to the folder that was open.
                Some(Code::Closed) => {
                    *self = Self::default();
                    extra(Opened::Reset);
                }
                _ => {}
            },
            other => extra(Opened::Data(other)),
        }
    }
}
