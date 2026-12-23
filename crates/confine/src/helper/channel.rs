//! The helper's end of the channel, over anything that can be read and written.

use std::io::{self, Read, Write};
use std::marker::PhantomData;

use serde::Serialize;
use zeroize::Zeroizing;

use super::Serve;
use crate::error::Lie;
use crate::secret::Secret;
use crate::wire::{self, BadHello, CHUNK, Frame, From, HEAD, Head, Hello, Kind};

/// What the channel is read from.
pub(super) type Side<'a> = dyn Read + 'a;

/// Why there are no more jobs.
#[derive(Debug)]
pub(super) enum Stop {
    /// my-mail has closed the channel between two jobs.
    Closed,
    /// The first word was no hello for this version.
    Hello(BadHello),
    /// my-mail said something that has no place there.
    Told(#[allow(dead_code)] Lie),
    /// The channel broke, or the work ended with an error.
    Work,
}

/// A frame, or `None` if the channel ended before it began.
fn next(input: &mut Side<'_>, message: u32) -> Result<Option<Frame>, Stop> {
    let mut head = [0; HEAD];
    let mut have = 0;
    while have < HEAD {
        match input.read(&mut head[have..]) {
            Ok(0) if have == 0 => return Ok(None),
            Ok(0) => return Err(Stop::Work),
            Ok(count) => have += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return Err(Stop::Work),
        }
    }
    let head = Head::read(head, From::Host, message).map_err(Stop::Told)?;
    let mut body = head.room();
    input.read_exact(&mut body).map_err(|_| Stop::Work)?;
    Ok(Some(Frame {
        kind: head.kind,
        body,
    }))
}

/// Writes one frame.
pub(super) fn say(output: &mut dyn Write, kind: Kind, body: &[u8]) -> io::Result<()> {
    let whole = wire::frame(kind, body).ok_or(io::ErrorKind::InvalidInput)?;
    output.write_all(&whole)?;
    output.flush()
}

/// The first word.
pub(super) fn greet(input: &mut Side<'_>, version: &str) -> Result<Hello, Stop> {
    match next(input, 0)? {
        None => Err(Stop::Closed),
        Some(Frame {
            kind: Kind::Hello,
            body,
        }) => Hello::unpack(&body, version).map_err(Stop::Hello),
        Some(_) => Err(Stop::Told(Lie::OutOfPlace)),
    }
}

/// One job after the other.
pub(super) fn jobs<S: Serve>(
    work: &mut S,
    input: &mut Side<'_>,
    output: &mut dyn Write,
    message: u32,
) -> Stop {
    loop {
        match job(work, input, output, message) {
            Ok(true) => {}
            Ok(false) => return Stop::Closed,
            Err(stop) => return stop,
        }
    }
}

/// One job; `false` if there was none.
fn job<S: Serve>(
    work: &mut S,
    input: &mut Side<'_>,
    output: &mut dyn Write,
    message: u32,
) -> Result<bool, Stop> {
    let request = match next(input, message)? {
        None => return Ok(false),
        Some(Frame {
            kind: Kind::Request,
            body,
        }) => wire::unpack(&body).map_err(Stop::Told)?,
        Some(_) => return Err(Stop::Told(Lie::OutOfPlace)),
    };
    let mut content = Input {
        channel: input,
        piece: Secret::plain(0),
        used: 0,
        ended: false,
    };
    let mut answers = Output {
        channel: output,
        piece: Zeroizing::new(Vec::with_capacity(HEAD + CHUNK)),
        message,
        answer: PhantomData,
    };
    work.serve(request, &mut content, &mut answers)
        .map_err(|_| Stop::Work)?;
    answers.flush().map_err(|_| Stop::Work)?;
    while !content.ended {
        content.refill()?;
    }
    say(output, Kind::Done, &[]).map_err(|_| Stop::Work)?;
    Ok(true)
}

/// The content that belongs to a request.
pub struct Input<'a> {
    channel: &'a mut Side<'a>,
    /// The piece that came last, wiped when the next one comes.
    piece: Secret,
    used: usize,
    ended: bool,
}

impl std::fmt::Debug for Input<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Input")
            .field("ended", &self.ended)
            .finish_non_exhaustive()
    }
}

impl Input<'_> {
    /// Takes the next piece in place of the last one.
    fn refill(&mut self) -> Result<(), Stop> {
        self.used = 0;
        // Wiped at once, not only when the next one is there.
        self.piece = Secret::plain(0);
        match next(self.channel, 0)? {
            Some(Frame {
                kind: Kind::Give,
                body,
            }) => self.piece = body,
            Some(Frame {
                kind: Kind::End, ..
            }) => self.ended = true,
            Some(_) => return Err(Stop::Told(Lie::OutOfPlace)),
            None => return Err(Stop::Work),
        }
        Ok(())
    }
}

impl Read for Input<'_> {
    fn read(&mut self, room: &mut [u8]) -> io::Result<usize> {
        if room.is_empty() {
            return Ok(0);
        }
        if self.used == self.piece.len() && !self.ended {
            self.refill()
                .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        }
        let rest = &self.piece[self.used..];
        let count = rest.len().min(room.len());
        room[..count].copy_from_slice(&rest[..count]);
        self.used += count;
        Ok(count)
    }
}

/// What goes back to my-mail: content by writing, and answers in between, in the order they are given.
pub struct Output<'a, A> {
    channel: &'a mut (dyn Write + 'a),
    /// The head of a frame and the content gathered for it. Empty when nothing waits.
    piece: Zeroizing<Vec<u8>>,
    message: u32,
    answer: PhantomData<fn(&A)>,
}

impl<A> std::fmt::Debug for Output<'_, A> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Output").finish_non_exhaustive()
    }
}

impl<A: Serialize> Output<'_, A> {
    /// Gives one answer, after all content that was written before it.
    ///
    /// # Errors
    /// [`InvalidInput`](io::ErrorKind::InvalidInput) if it is larger than my-mail takes (`Limits::message`);
    /// nothing was sent then, and a smaller one can be. Every other error means that the channel is broken.
    pub fn answer(&mut self, answer: &A) -> io::Result<()> {
        let whole =
            wire::pack(Kind::Answer, answer, self.message).ok_or(io::ErrorKind::InvalidInput)?;
        self.flush()?;
        self.channel.write_all(&whole)?;
        self.channel.flush()
    }
}

impl<A> Write for Output<'_, A> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.piece.len() == HEAD + CHUNK {
            self.flush()?;
        }
        if self.piece.is_empty() {
            self.piece.resize(HEAD, 0);
        }
        // The room for a whole piece was taken at the start, so it never moves and leaves no copy.
        let count = bytes.len().min(HEAD + CHUNK - self.piece.len());
        self.piece.extend_from_slice(&bytes[..count]);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.piece.len() > HEAD {
            wire::close(Kind::Take, &mut self.piece).ok_or(io::ErrorKind::InvalidInput)?;
            self.channel.write_all(&self.piece)?;
        }
        self.piece.clear();
        self.channel.flush()
    }
}
