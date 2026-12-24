//! A server to send through: the way in, the sign-in, and a message handed over.

use std::error::Error;
use std::fmt;
use std::future::Future;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use my_mail_net::sasl::{Exchange, Mechanism};
use my_mail_net::{
    Credential, Host, NetError, Pace, PlainStream, Reach, SecureStream, TlsClient, Trust,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio::time::{Instant, timeout};

use crate::capabilities::Capabilities;
use crate::command;
use crate::content::{BLOCK, MessageFacts, Outflow};
use crate::envelope::Envelope;
use crate::error::{BadAnswer, Broken, NotSent, OpenError, SendError, SignInError, Step, Unknown};
use crate::reply::{Answer, Kind};
use crate::session::{Accepted, Next, Transaction, contradiction, judge};
use crate::wire::Wire;

/// How long the server may take to forget a message it refused. The caller waits for it with the
/// result in hand.
const RESET_LIMIT: Duration = Duration::from_secs(10);
/// How long a server gets to answer the question behind its no to a whole message. A real answer that
/// comes later than this is not heard any more, so silence means that nobody knows.
const LAST_WORDS_LIMIT: Duration = Duration::from_secs(30);
/// More answers than were ever asked for by then.
const MOST_LAST_WORDS: usize = 4;

/// How the connection is encrypted. There is no way without.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Security {
    /// TLS from the first byte (port 465), the better way (RFC 8314).
    Tls,
    /// `STARTTLS` (port 587). A server that does not offer it is left at once.
    StartTls,
    /// None: a fake server of the tests, on this computer only.
    #[cfg(feature = "test-endpoints")]
    PretendTls,
}

/// A server that takes mail from its users.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    /// Its name.
    pub host: Host,
    /// Its port.
    pub port: u16,
    /// How the connection is encrypted.
    pub security: Security,
    /// Which addresses the name may lead to, now and at every later connection.
    pub reach: Reach,
    /// Whom to believe.
    pub trust: Trust,
}

/// A stream whose server was verified: what may see a password. Nothing outside this crate can
/// make another one.
pub(crate) trait Verified: AsyncRead + AsyncWrite + Unpin {}

impl Verified for SecureStream {}

#[cfg(any(test, feature = "fuzzing"))]
impl Verified for tokio::io::DuplexStream {}
#[cfg(test)]
impl Verified for tokio::io::BufStream<tokio::io::DuplexStream> {}

/// A connection to a verified server, before the sign-in.
///
/// Every step has the time limit of RFC 5321, which is minutes: a caller with an impatient user
/// drops the future, which closes the connection.
pub struct Connection {
    wire: Wire<SecureStream>,
    capabilities: Capabilities,
    host: Host,
    port: u16,
}

impl fmt::Debug for Connection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Connection")
    }
}

impl Connection {
    /// Connects, verifies the server and asks what it can do.
    ///
    /// # Errors
    ///
    /// [`OpenError`]. Nothing about the user was said by then.
    pub async fn open(tls: &TlsClient, server: &Server) -> Result<Self, OpenError> {
        let Server {
            host,
            port,
            reach,
            trust,
            ..
        } = server;
        let mut wire = match server.security {
            Security::Tls => {
                let mut wire = Wire::new(tls.connect(host, *port, reach, *trust).await?);
                greeting(&mut wire).await?;
                wire
            }
            Security::StartTls => {
                let plain = PlainStream::connect(host, *port, reach).await?;
                let (plain, unread) = start_tls(plain).await?;
                // A new `Wire`, so that nothing said before the encryption is remembered.
                Wire::new(tls.upgrade(plain, &unread, *trust).await?)
            }
            #[cfg(feature = "test-endpoints")]
            Security::PretendTls => {
                let plain = PlainStream::connect(host, *port, reach).await?;
                let mut wire = Wire::new(SecureStream::pretend(plain)?);
                greeting(&mut wire).await?;
                wire
            }
        };
        let capabilities = hello(&mut wire).await?;
        Ok(Self {
            wire,
            capabilities,
            host: host.clone(),
            port: *port,
        })
    }

    /// What the server can do.
    #[must_use]
    pub fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    /// Signs in with the strongest way the server offers. Tried once: a refused password is never
    /// shown a second time.
    ///
    /// # Errors
    ///
    /// [`SignInError`]; the connection is closed then.
    pub async fn sign_in(mut self, credential: Credential) -> Result<Sender, SignInError> {
        sign_in(
            &mut self.wire,
            &self.capabilities,
            credential,
            self.host,
            self.port,
        )
        .await?;
        Ok(Sender {
            wire: self.wire,
            capabilities: self.capabilities,
        })
    }

    /// Closes the connection politely. Takes a few seconds at most.
    pub async fn quit(self) {
        self.wire.leave(command::QUIT).await;
    }
}

/// A connection that is signed in and sends messages, one after the other.
pub struct Sender {
    wire: Wire<SecureStream>,
    capabilities: Capabilities,
}

impl fmt::Debug for Sender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Sender")
    }
}

impl Sender {
    /// What the server can do.
    #[must_use]
    pub fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    /// Whether another message can go through this connection, as far as is known.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.wire.in_step
    }

    /// Hands one sealed message to the server, once. Nothing is ever tried again here.
    ///
    /// `message` gives exactly the bytes `facts` was read from. They leave as they are, streamed.
    ///
    /// `mark` is called at most once: when all of the message but its end has left, right before
    /// the end does. It writes down, durably, that the message may be sent from now on; when it
    /// fails, the end does not leave. So after a crash a message without the mark was not sent, and
    /// one with it is unknown.
    ///
    /// When `stop` completes, sending ends at once with [`NotSent::Stopped`] or [`Unknown`],
    /// whichever is true. While `mark` is still writing it is the first: its future is dropped, and the end does not leave, though what it
    /// began can go on and be written afterwards. Whoever stores this end takes such a mark away, after it. (Dropping the future is safe too, but then only the mark tells.) Without
    /// a wish to stop it is [`std::future::pending`].
    ///
    /// # Errors
    ///
    /// [`SendError::NotSent`] when nobody gets the message, for certain, though the mark may have
    /// been written; [`SendError::Unknown`] when its end may have left and no answer came, or answers
    /// that contradict each other. After the whole message was refused the connection is over
    /// ([`Sender::is_open`]).
    pub async fn send<R, M, F>(
        &mut self,
        envelope: &Envelope,
        facts: MessageFacts,
        message: R,
        mark: M,
        stop: impl Future<Output = ()>,
    ) -> Result<Accepted, SendError>
    where
        R: AsyncRead + Unpin,
        M: FnOnce() -> F,
        F: Future<Output = Result<(), Box<dyn Error + Send + Sync>>>,
    {
        let parcel = Parcel {
            envelope,
            facts,
            message,
        };
        send(&mut self.wire, &self.capabilities, parcel, mark, stop).await
    }

    /// Closes the connection politely. Takes a few seconds at most, and changes nothing about what
    /// was sent.
    pub async fn quit(self) {
        self.wire.leave(command::QUIT).await;
    }
}

/// The server's yes to a step before the sign-in, or why there is none.
fn expect(answer: Answer, step: Step, code: u16) -> Result<Answer, OpenError> {
    if answer.code == code {
        Ok(answer)
    } else if answer.kind() == Kind::No {
        let reply = answer.into_reply();
        Err(OpenError::Refused { step, reply })
    } else {
        Err(Broken::from(BadAnswer::OutOfTurn).into())
    }
}

pub(crate) async fn greeting<S>(wire: &mut Wire<S>) -> Result<(), OpenError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let answer = wire.answer_to(Step::Greeting).await?;
    expect(answer, Step::Greeting, 220).map(drop)
}

pub(crate) async fn hello<S>(wire: &mut Wire<S>) -> Result<Capabilities, OpenError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    wire.say(command::HELLO).await?;
    let answer = wire.answer_to(Step::Hello).await?;
    let answer = expect(answer, Step::Hello, 250)?;
    Ok(Capabilities::read(&answer))
}

/// The few words before the encryption. Gives the connection back with what was received behind the
/// server's yes: there should be nothing, and [`TlsClient::upgrade`] insists on it.
async fn start_tls(plain: PlainStream) -> Result<(PlainStream, Vec<u8>), OpenError> {
    let mut wire = Wire::new(plain);
    greeting(&mut wire).await?;
    // Good for this question only, and thrown away: anyone on the way can have written it.
    if !hello(&mut wire).await?.starttls {
        return Err(NetError::NoStartTls.into());
    }
    wire.say(command::STARTTLS).await?;
    if wire.answer_to(Step::StartTls).await?.code != 220 {
        return Err(NetError::NoStartTls.into());
    }
    Ok(wire.into_parts())
}

pub(crate) async fn sign_in<S: Verified>(
    wire: &mut Wire<S>,
    capabilities: &Capabilities,
    credential: Credential,
    host: Host,
    port: u16,
) -> Result<(), SignInError> {
    let mechanism = Mechanism::choose(capabilities.mechanisms(), &credential)
        .ok_or(SignInError::NoMechanism)?;
    tracing::debug!(mechanism = mechanism.name(), "signing in");
    let mut exchange = Exchange::new(mechanism, credential, host, port)?;
    let mut initial = exchange.initial();
    let (line, is_complete) = command::sign_in(mechanism.name(), initial.as_ref().map(|i| &i[..]));
    if is_complete {
        initial = None;
    }
    wire.say(&line).await?;
    loop {
        let answer = wire.answer_to(Step::SignIn).await?;
        match answer.kind() {
            Kind::No => return Err(SignInError::Refused(answer.into_reply())),
            Kind::Yes => return Ok(exchange.finish()?),
            Kind::GoOn => {}
        }
        // What did not fit into the command answers the first, empty question.
        let response = if let Some(initial) = initial.take() {
            initial
        } else {
            let question = answer.lines[0].trim_ascii();
            match BASE64.decode(question) {
                Ok(question) => exchange.respond(&question).await?,
                // What `LOGIN` asks was never written down, and some ask in plain words.
                Err(_) if mechanism == Mechanism::Login => exchange.respond(question).await?,
                Err(_) => return Err(Broken::from(BadAnswer::NotAnAnswer).into()),
            }
        };
        wire.say(&command::sign_in_answer(&response)).await?;
    }
}

/// What is sent.
pub(crate) struct Parcel<'a, R> {
    pub(crate) envelope: &'a Envelope,
    pub(crate) facts: MessageFacts,
    pub(crate) message: R,
}

pub(crate) async fn send<S, R, M, F>(
    wire: &mut Wire<S>,
    capabilities: &Capabilities,
    parcel: Parcel<'_, R>,
    mark: M,
    stop: impl Future<Output = ()>,
) -> Result<Accepted, SendError>
where
    S: Verified,
    R: AsyncRead + Unpin,
    M: FnOnce() -> F,
    F: Future<Output = Result<(), Box<dyn Error + Send + Sync>>>,
{
    let mut transaction = Transaction::new(capabilities, parcel.envelope, parcel.facts)?;
    if !wire.in_step {
        return Err(NotSent::Broken(Broken::Closed).into());
    }
    wire.in_step = false;
    let mut end_may_have_left = false;
    let result = tokio::select! {
        // An answer that is there counts, even when the caller gives up at the same moment.
        biased;
        result = hand_over(wire, &mut transaction, parcel, mark, &mut end_may_have_left) => result,
        () = stop => Err(if end_may_have_left {
            Unknown { cause: None }.into()
        } else {
            NotSent::Stopped.into()
        }),
    };
    // Not a part of what can be stopped: the answer is there, and this takes seconds.
    let result = if end_may_have_left {
        confirm(wire, result).await
    } else {
        result
    };
    match &result {
        Ok(_) => tracing::debug!("the server took the message"),
        Err(SendError::NotSent(error)) => tracing::debug!(%error, "the message was not sent"),
        Err(SendError::Unknown(_)) => {
            tracing::warn!(
                "the connection ended before the server said whether it took the message"
            );
        }
    }
    if wire.in_step && transaction.began() {
        wire.in_step = timeout(RESET_LIMIT, reset(wire)).await.unwrap_or(false);
    }
    result
}

/// Makes sure that the answer to the whole message was one. A server may say something by itself just
/// when the end of the message leaves, and its real answer comes a moment later; to send again after
/// a no that was none would deliver the message twice.
///
/// The two questions are chosen by how servers count what belongs to no message:
///
/// - After a yes, `RSET`. Exim lets ten other commands pass on a connection, `NOOP` among them, and
///   then leaves with a `554`; one `RSET` for each message is free. Postfix allows a hundred and
///   starts anew with each message it takes, Sendmail slows down after some `NOOP`s and never for
///   `RSET`. Microsoft does not say what Exchange counts.
/// - After a no, `EHLO`, whose answer alone can be recognised, so that a server's answer to a goodbye,
///   or its silence, has no say. The connection is not used again: Sendmail slows down after three.
///
/// What cannot be told, and is taken as it was said: a server that says no by itself and closes the
/// connection without its answer; and one that says yes by itself and then no more than a single
/// no, or nothing for a while.
async fn confirm<S: Verified>(
    wire: &mut Wire<S>,
    result: Result<Accepted, SendError>,
) -> Result<Accepted, SendError> {
    match result {
        Err(SendError::NotSent(why)) => {
            wire.in_step = false;
            let _ = wire.write(command::HELLO).await;
            let stands = stays_with_its_no(wire).await;
            // Its answer is of no interest.
            let _ = timeout(RESET_LIMIT, wire.write(command::QUIT)).await;
            if stands {
                Err(why.into())
            } else {
                Err(contradiction())
            }
        }
        Ok(accepted) if wire.in_step => {
            wire.in_step = false;
            if wire.write(command::RESET).await.is_err() {
                return Ok(accepted);
            }
            match wire.answer(RESET_LIMIT).await {
                Ok(answer) if answer.kind() == Kind::Yes => {
                    wire.in_step = wire.is_read();
                    Ok(accepted)
                }
                // Either it refuses `RSET`, because it has enough of this connection, or this is the
                // answer to the message and the one to `RSET` is still to come.
                Ok(answer) if answer.kind() == Kind::No => match wire.answer(RESET_LIMIT).await {
                    Ok(more) if !more.is_goodbye() => Err(contradiction()),
                    _ => Ok(accepted),
                },
                _ => Ok(accepted),
            }
        }
        other => other,
    }
}

/// Hears a server out that said no, up to its answer to `EHLO`. Whether it took nothing back.
async fn stays_with_its_no<S: Verified>(wire: &mut Wire<S>) -> bool {
    let mut limit = LAST_WORDS_LIMIT;
    let mut said_no_again = false;
    for _ in 0..MOST_LAST_WORDS {
        match wire.answer(limit).await {
            Ok(answer) if Capabilities::are_in(&answer) => return true,
            Ok(answer) if answer.kind() == Kind::No => {
                // To the message or to `EHLO`; nothing more has to come.
                said_no_again = true;
                limit = RESET_LIMIT;
            }
            Ok(_) | Err(Broken::BadAnswer(_)) => return false,
            // It may still be looking at the message.
            Err(Broken::Timeout) => return said_no_again,
            Err(_) => return true,
        }
    }
    said_no_again
}

/// Makes the server forget the envelope of a message that was refused.
async fn reset<S: Verified>(wire: &mut Wire<S>) -> bool {
    wire.in_step = false;
    wire.say(command::RESET).await.is_ok()
        && wire
            .answer(RESET_LIMIT)
            .await
            .is_ok_and(|answer| answer.kind() == Kind::Yes)
}

async fn hand_over<S, R, M, F>(
    wire: &mut Wire<S>,
    transaction: &mut Transaction<'_>,
    parcel: Parcel<'_, R>,
    mark: M,
    end_may_have_left: &mut bool,
) -> Result<Accepted, SendError>
where
    S: Verified,
    R: AsyncRead + Unpin,
    M: FnOnce() -> F,
    F: Future<Output = Result<(), Box<dyn Error + Send + Sync>>>,
{
    let mut is_leaving = false;
    loop {
        match transaction.next() {
            Next::Say(commands) => wire.say(&commands).await.map_err(NotSent::from)?,
            Next::Listen(step) => {
                let answer = wire.answer_to(step).await.map_err(NotSent::from)?;
                is_leaving |= answer.is_goodbye();
                transaction
                    .take(answer)
                    .map_err(|bad| NotSent::Broken(bad.into()))?;
            }
            Next::Message => break,
            Next::Over(not_sent) => {
                // Every question was answered; only a goodbye ends more than this message.
                wire.in_step = !is_leaving;
                return Err(not_sent.into());
            }
        }
    }
    stream(wire, parcel.facts, parcel.message).await?;

    // The server has everything but the end. It must still be there and silent, or the message is
    // known not to be sent, and the mark would say less than is known.
    wire.quiet().await.map_err(NotSent::from)?;
    mark().await.map_err(NotSent::NotMarked)?;
    wire.quiet().await.map_err(NotSent::from)?;

    *end_may_have_left = true;
    let unsent = wire.write(Outflow::END).await.err();
    let answer = match &unsent {
        None => wire.answer_to(Step::Message).await,
        // It may have said why before it stopped listening.
        Some(_) => wire.answer(RESET_LIMIT).await,
    };
    let answer = match answer {
        Ok(answer) => answer,
        Err(broken) => {
            let cause = Some(unsent.unwrap_or(broken));
            return Err(Unknown { cause }.into());
        }
    };
    let is_goodbye = answer.is_goodbye();
    let more = wire.answer_at_hand();
    let is_alone = more.is_none() && wire.is_read();
    let result = judge(answer, more.as_ref(), unsent.is_none());
    wire.in_step = unsent.is_none()
        && !is_goodbye
        && is_alone
        && !matches!(result, Err(SendError::Unknown(_)));
    result
}

/// Sends the message without its end.
async fn stream<S, R>(
    wire: &mut Wire<S>,
    facts: MessageFacts,
    mut message: R,
) -> Result<(), NotSent>
where
    S: Verified,
    R: AsyncRead + Unpin,
{
    let mut flow = Outflow::new(facts);
    let mut pace = Pace::default();
    let mut block = vec![0; BLOCK];
    let mut out = Vec::with_capacity(BLOCK + BLOCK / 8);
    loop {
        let read = message
            .read(&mut block)
            .await
            .map_err(NotSent::Unreadable)?;
        if read == 0 {
            break;
        }
        out.clear();
        flow.feed(&block[..read], &mut out)?;
        let began = Instant::now();
        // Out to the network each time, so that the time tells how fast it goes.
        wire.send_block(&out, true).await?;
        pace.count(out.len(), began.elapsed());
        if pace.is_too_slow() {
            return Err(NotSent::TooSlow);
        }
    }
    flow.finish()?;
    wire.send_block(&[], true).await?;
    Ok(())
}
