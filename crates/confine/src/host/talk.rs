//! One job: the request and the content go out while answers and content come in.
//!
//! Both happen at once. A helper that answers while it reads would otherwise wait for my-mail to read, and
//! my-mail for the helper.

use std::marker::PhantomData;

use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use zeroize::Zeroizing;

pub(super) use super::listen::Broken;
use super::listen::Reader;
use super::process::Process;
use super::{Event, Failure};
use crate::error::{Error, Lie, Place, Source};
use crate::limits::Limits;
use crate::secret::Secret;
use crate::wire::{self, CHUNK, Frame, HEAD, Kind};

/// What is still to be sent.
struct Outgoing<C> {
    content: C,
    /// How much more content may come.
    room: u64,
    /// The frame that is being sent, and how much of it is through. Wiped when it is.
    frame: Secret,
    sent: usize,
    /// Where the next piece is read into.
    piece: Zeroizing<Vec<u8>>,
    then: Then,
}

/// What follows the frame that is being sent.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Then {
    /// More content, or its end.
    Content,
    /// Nothing: this was the end.
    Nothing,
    /// The helper takes nothing any more. What it said last, or how it ended, tells why.
    Refused,
}

impl<C: AsyncRead + Unpin> Outgoing<C> {
    fn is_waiting(&self) -> bool {
        self.sent < self.frame.len() || self.then == Then::Content
    }

    /// Everything has reached the helper.
    fn is_through(&self) -> bool {
        self.sent == self.frame.len() && self.then == Then::Nothing
    }

    /// Goes one step further. Each step waits once and changes something only after that, so it can be dropped.
    async fn advance(&mut self, to: &mut (impl AsyncWrite + Unpin)) -> Result<(), Error> {
        if self.sent < self.frame.len() {
            match to.write(&self.frame[self.sent..]).await {
                Ok(count) if count > 0 => self.sent += count,
                _ => {
                    self.sent = self.frame.len();
                    self.then = Then::Refused;
                }
            }
            if self.sent == self.frame.len() {
                self.frame = Secret::plain(0);
                self.sent = 0;
            }
            return Ok(());
        }
        let count = self
            .content
            .read(&mut self.piece[HEAD..])
            .await
            .map_err(Error::Content)?;
        self.room = self
            .room
            .checked_sub(count as u64)
            .ok_or(Error::ContentTooBig)?;
        let kind = if count == 0 {
            self.then = Then::Nothing;
            Kind::End
        } else {
            Kind::Give
        };
        self.frame =
            wire::frame(kind, &self.piece[HEAD..HEAD + count]).ok_or(Error::ContentTooBig)?;
        Ok(())
    }
}

/// The state of one job.
pub(super) struct Talk<A, C> {
    out: Outgoing<C>,
    /// How much may still come.
    answers: u64,
    content: u64,
    message: u32,
    begun: bool,
    /// What a panic may name.
    sources: &'static [Source],
    answer: PhantomData<fn() -> A>,
}

impl<A, C> Talk<A, C> {
    /// Whether the helper may have heard of it.
    pub(super) fn has_begun(&self) -> bool {
        self.begun
    }
}

impl<A: DeserializeOwned, C: AsyncRead + Unpin> Talk<A, C> {
    /// A job that has not begun, or `None` if the request is too large.
    pub(super) fn new<R: Serialize>(
        request: &R,
        content: C,
        limits: &Limits,
        sources: &'static [Source],
    ) -> Option<Self> {
        let message = limits.message();
        Some(Self {
            out: Outgoing {
                content,
                room: limits.content_in,
                frame: wire::pack(Kind::Request, request, message)?,
                sent: 0,
                piece: Zeroizing::new(vec![0; HEAD + CHUNK]),
                then: Then::Content,
            },
            answers: limits.answers,
            content: limits.content_out,
            message,
            begun: false,
            sources,
            answer: PhantomData,
        })
    }

    pub(super) async fn next(
        &mut self,
        process: &mut Process,
    ) -> Result<Option<Event<A>>, Failure> {
        self.step(&mut process.reader, &mut process.output, &mut process.input)
            .await
    }

    /// The next event, or `None` at the end of the job.
    pub(super) async fn step(
        &mut self,
        reader: &mut Reader,
        from: &mut (impl AsyncRead + Unpin),
        to: &mut (impl AsyncWrite + Unpin),
    ) -> Result<Option<Event<A>>, Failure> {
        self.begun = true;
        loop {
            let frame = tokio::select! {
                frame = reader.next(from, self.message) => frame.map_err(Failure::from)?,
                result = self.out.advance(to), if self.out.is_waiting() => {
                    result?;
                    continue;
                }
            };
            return self.hear(frame);
        }
    }

    fn hear(&mut self, frame: Frame) -> Result<Option<Event<A>>, Failure> {
        let Frame { kind, body } = frame;
        let take = |room: &mut u64, size: usize| {
            *room = room.checked_sub(size as u64).ok_or(Error::TooMuch)?;
            Ok::<(), Error>(())
        };
        match kind {
            Kind::Answer => {
                // With its head, or answers without content would be free.
                take(&mut self.answers, HEAD + body.len())?;
                let answer = wire::unpack(&body).map_err(Error::Nonsense)?;
                Ok(Some(Event::Answer(answer)))
            }
            Kind::Take => {
                take(&mut self.content, body.len())?;
                Ok(Some(Event::Content(body.into_plain())))
            }
            Kind::Done if self.out.is_through() => Ok(None),
            Kind::Done => Err(Error::Nonsense(Lie::TooSoon).into()),
            Kind::Panicked => Err(Error::Panicked(Place::find(&body, self.sources)).into()),
            _ => Err(Error::Nonsense(Lie::OutOfPlace).into()),
        }
    }
}
