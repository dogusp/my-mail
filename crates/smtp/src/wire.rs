//! One connection as a line of questions and answers, with a time limit on each.
//!
//! A server speaks only when it was asked something. Whatever it says at another moment is noticed
//! before the next word goes out, so that an answer is never taken for one to a later question.

use std::future::poll_fn;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll, ready};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::task::{unconstrained, yield_now};
use tokio::time::{Instant, timeout, timeout_at};

use crate::error::{BadAnswer, Broken, Step};
use crate::reply::{Answer, Kind, ReplyReader};

const MINUTE: Duration = Duration::from_secs(60);
/// How long a block of the message may take to go out (RFC 5321, 4.5.3.2.5), and any command.
const BLOCK_LIMIT: Duration = MINUTE.saturating_mul(3);
/// How long a server that already spoke out of turn or stopped listening gets to say why.
const REASON_LIMIT: Duration = Duration::from_secs(5);

impl Step {
    /// How long the server may take to answer (RFC 5321, 4.5.3.2). The RFC names no time for
    /// `EHLO`, `STARTTLS` and `AUTH`; they get that of the other commands.
    pub(crate) fn limit(self) -> Duration {
        match self {
            Self::Data => 2 * MINUTE,
            // A shorter wait here is what makes people get a message twice.
            Self::Message => 10 * MINUTE,
            _ => 5 * MINUTE,
        }
    }
}

pub(crate) struct Wire<S> {
    stream: S,
    reader: ReplyReader,
    /// Whether both sides agree on whose turn it is. Taken away while a message is handed over, so
    /// that a connection left in the middle is never used again.
    pub(crate) in_step: bool,
}

impl<S: AsyncRead + AsyncWrite + Unpin> Wire<S> {
    pub(crate) fn new(stream: S) -> Self {
        Self {
            stream,
            reader: ReplyReader::default(),
            in_step: true,
        }
    }

    /// The connection, and what was received and not read yet.
    pub(crate) fn into_parts(self) -> (S, Vec<u8>) {
        let unread = self.reader.unread().to_vec();
        (self.stream, unread)
    }

    /// Receives something. An error, or the end of the connection, is a [`Broken`].
    fn poll_receive(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Broken>> {
        let mut space = [0; 4096];
        let mut space = ReadBuf::new(&mut space);
        ready!(Pin::new(&mut self.stream).poll_read(cx, &mut space)).map_err(broken)?;
        if space.filled().is_empty() {
            return Poll::Ready(Err(Broken::Closed));
        }
        self.reader.push(space.filled());
        Poll::Ready(Ok(()))
    }

    /// Waits for the server's next answer.
    pub(crate) async fn answer(&mut self, limit: Duration) -> Result<Answer, Broken> {
        let end = Instant::now() + limit;
        loop {
            if let Some(answer) = self.reader.next()? {
                return Ok(answer);
            }
            timeout_at(end, poll_fn(|cx| self.poll_receive(cx)))
                .await
                .map_err(|_| Broken::Timeout)??;
        }
    }

    /// Waits for the answer to a step.
    pub(crate) async fn answer_to(&mut self, step: Step) -> Result<Answer, Broken> {
        let answer = self.answer(step.limit()).await;
        match &answer {
            Ok(answer) => tracing::debug!(?step, code = answer.code, "the server answered"),
            Err(error) => tracing::debug!(?step, %error, "the server did not answer"),
        }
        answer
    }

    /// The next answer, if it was received already.
    pub(crate) fn answer_at_hand(&mut self) -> Option<Answer> {
        self.reader.next().ok().flatten()
    }

    /// Whether nothing is left of what was received.
    pub(crate) fn is_read(&self) -> bool {
        self.reader.is_empty()
    }

    /// Makes sure that the server has nothing to say, and is still there.
    pub(crate) async fn quiet(&mut self) -> Result<(), Broken> {
        // The runtime learns here what arrived meanwhile.
        yield_now().await;
        let received = unconstrained(poll_fn(|cx| {
            Poll::Ready(match self.poll_receive(cx) {
                Poll::Pending => None,
                Poll::Ready(received) => Some(received),
            })
        }))
        .await;
        if let Some(received) = received {
            received?;
        }
        if self.is_read() {
            Ok(())
        } else {
            Err(self.outburst().await)
        }
    }

    /// What a server says that was not asked: why it ends the conversation, or nonsense.
    async fn outburst(&mut self) -> Broken {
        match self.answer(REASON_LIMIT).await {
            Ok(answer) if answer.kind() == Kind::No => Broken::Goodbye(answer.into_reply()),
            Ok(_) => BadAnswer::OutOfTurn.into(),
            Err(broken) => broken,
        }
    }

    /// A server that no longer listens may have said why before it closed the connection.
    async fn reason(&mut self, broken: Broken) -> Broken {
        match self.answer(REASON_LIMIT).await {
            Ok(answer) if answer.kind() == Kind::No => Broken::Goodbye(answer.into_reply()),
            _ => broken,
        }
    }

    /// Sends a command; the server must have nothing to say when it goes.
    pub(crate) async fn say(&mut self, command: &[u8]) -> Result<(), Broken> {
        self.quiet().await?;
        match self.write(command).await {
            Ok(()) => Ok(()),
            Err(broken) => Err(self.reason(broken).await),
        }
    }

    /// Sends bytes without a look at what the server says.
    pub(crate) async fn write(&mut self, bytes: &[u8]) -> Result<(), Broken> {
        timeout(BLOCK_LIMIT, async {
            self.stream.write_all(bytes).await?;
            self.stream.flush().await
        })
        .await
        .map_err(|_| Broken::Timeout)?
        .map_err(broken)
    }

    /// Sends a block of the message, all of it out to the network when `flush`. A server that says
    /// anything meanwhile ends it: the message is not whole yet, so it can only be a no.
    pub(crate) async fn send_block(&mut self, block: &[u8], flush: bool) -> Result<(), Broken> {
        enum End {
            Sent,
            Interrupted,
        }
        let mut rest = block;
        let end = timeout(
            BLOCK_LIMIT,
            poll_fn(|cx| {
                if let Poll::Ready(received) = self.poll_receive(cx) {
                    return Poll::Ready(received.map(|()| End::Interrupted));
                }
                while !rest.is_empty() {
                    let sent = ready!(Pin::new(&mut self.stream).poll_write(cx, rest));
                    match sent.map_err(broken)? {
                        0 => return Poll::Ready(Err(Broken::Closed)),
                        sent => rest = &rest[sent..],
                    }
                }
                if flush {
                    ready!(Pin::new(&mut self.stream).poll_flush(cx)).map_err(broken)?;
                }
                Poll::Ready(Ok(End::Sent))
            }),
        )
        .await;
        match end {
            Ok(Ok(End::Sent)) => Ok(()),
            Ok(Ok(End::Interrupted)) => Err(self.outburst().await),
            Ok(Err(broken)) => Err(self.reason(broken).await),
            Err(_) => Err(Broken::Timeout),
        }
    }

    /// Says goodbye. Whether the server hears it changes nothing.
    pub(crate) async fn leave(mut self, goodbye: &[u8]) {
        let polite = async {
            if self.in_step && self.say(goodbye).await.is_ok() {
                let _ = self.answer(REASON_LIMIT).await;
            }
            let _ = self.stream.shutdown().await;
        };
        let _ = timeout(REASON_LIMIT, polite).await;
    }
}

fn broken(error: io::Error) -> Broken {
    match error.kind() {
        // TLS says so of a connection that ended without a goodbye of its own.
        io::ErrorKind::UnexpectedEof => Broken::Closed,
        _ => Broken::Failed(error),
    }
}
