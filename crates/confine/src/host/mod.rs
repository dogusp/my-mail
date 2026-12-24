//! my-mail's side: starting a helper, giving it jobs, ending it.

mod listen;
mod process;
mod talk;

use std::ffi::OsString;
use std::fmt;
use std::fs::File;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::AsyncRead;
use tokio::time::Instant;

use crate::error::{Died, Error, Lie, Source};
use crate::limits::Limits;
use crate::sys::{self, NotStarted};
use crate::wire::{self, Confinement, Hello, Kind};
use process::Process;
use talk::{Broken, Talk};

/// Which program is started, and what is handed to it.
#[derive(Debug)]
pub struct Program {
    path: PathBuf,
    file: Option<File>,
    sources: &'static [Source],
}

impl Program {
    /// The program at this place, a full path. It has to be one of my-mail's own: it is locked in by what is
    /// written in it.
    #[must_use]
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            file: None,
            sources: &[],
        }
    }

    /// The program of this name in the folder my-mail itself was started from, as every package has it.
    ///
    /// # Errors
    /// When the system does not say where my-mail is.
    pub fn beside_this_one(name: &str) -> io::Result<Self> {
        let mut path = std::env::current_exe()?;
        path.set_file_name(OsString::from(format!(
            "{name}{}",
            std::env::consts::EXE_SUFFIX
        )));
        Ok(Self::at(path))
    }

    /// Hands an open file over, the only one the helper will ever have. It has to be a plain file, open for
    /// reading only.
    ///
    /// It is opened anew for this helper, so it is read from its beginning, and where one side reads changes
    /// nothing for the other.
    ///
    /// # Errors
    /// [`Error::UnfitFile`] for any other file, and [`Error::Start`] if it can no longer be opened.
    pub fn with_file(mut self, file: &File) -> Result<Self, Error> {
        if !sys::fits(file).map_err(Error::Start)? {
            return Err(Error::UnfitFile);
        }
        self.file = Some(sys::reopen(file).map_err(Error::Start)?);
        Ok(self)
    }

    /// Names the program's own source files, so that an error can say where it panicked. Without them it says
    /// [`Place::Elsewhere`](crate::Place::Elsewhere).
    #[must_use]
    pub fn with_sources(mut self, sources: &'static [Source]) -> Self {
        self.sources = sources;
        self
    }
}

/// A running helper, locked in.
///
/// It lives until it is dropped, [ended](Self::end), or a job fails. Ending it is also what wipes its memory for
/// certain, so it should not be kept for longer than it is needed.
///
/// Everything here has to run inside a Tokio runtime with its clock and its input and output switched on.
pub struct Helper {
    /// `None` once it has ended.
    process: Option<Process>,
    limits: Limits,
    confinement: Confinement,
    sources: &'static [Source],
}

impl fmt::Debug for Helper {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Helper")
            .field("is_running", &self.process.is_some())
            .field("confinement", &self.confinement)
            .finish_non_exhaustive()
    }
}

impl Helper {
    /// Starts one and waits until it is locked in.
    ///
    /// # Errors
    /// [`Error::NotConfined`] if this system cannot lock it in, and any other if it does not start, comes from
    /// another version, or is not ready in time.
    pub async fn start(program: Program, limits: Limits) -> Result<Self, Error> {
        sys::ready().map_err(Error::NotConfined)?;
        let hello = Hello {
            memory: limits.memory,
            message: limits.message(),
            processor: limits.processor(),
            file: program.file.is_some(),
        };
        // One limit for all of it: the thread that starts helpers may be held up as well. If a process comes too
        // late, it is ended at once.
        let since = Instant::now();
        let start = Process::start(program.path, program.file, hello);
        let mut process = tokio::time::timeout(limits.start, start)
            .await
            .map_err(|_| Error::TimedOut(limits.start))?
            .map_err(|why| match why {
                NotStarted::Io(error) => Error::Start(error),
                NotStarted::Refused(refusal) => Error::NotConfined(refusal),
            })?;
        let rest = limits.start.saturating_sub(since.elapsed());
        let result = match tokio::time::timeout(rest, Self::greet(&mut process, hello)).await {
            Ok(result) => result,
            Err(_) => Err(Failure::Known(Error::TimedOut(limits.start))),
        };
        match result {
            Ok(confinement) => {
                tracing::debug!(?confinement, "a helper is running");
                Ok(Self {
                    process: Some(process),
                    limits,
                    confinement,
                    sources: program.sources,
                })
            }
            Err(failure) => Err(finish(process, failure).await),
        }
    }

    /// Says hello and hears that the helper is ready.
    async fn greet(process: &mut Process, hello: Hello) -> Result<Confinement, Failure> {
        let whole = wire::frame(Kind::Hello, &hello.pack(wire::VERSION))
            .ok_or(Failure::Known(Error::RequestTooBig))?;
        // If it is gone already, what it said before tells why.
        let _ = tokio::io::AsyncWriteExt::write_all(&mut process.input, &whole).await;
        let frame = process
            .reader
            .next(&mut process.output, 0)
            .await
            .map_err(Failure::from)?;
        match frame.kind {
            Kind::Ready => Ok(Confinement::unpack(&frame.body).map_err(Error::Nonsense)?),
            Kind::Refused => Err(Failure::Known(
                match wire::unpack_refusal(&frame.body).map_err(Error::Nonsense)? {
                    Some(refusal) => Error::NotConfined(refusal),
                    None => Error::OtherVersion,
                },
            )),
            _ => Err(Failure::Known(Error::Nonsense(Lie::OutOfPlace))),
        }
    }

    /// How well this helper is locked in.
    #[must_use]
    pub fn confinement(&self) -> Confinement {
        self.confinement
    }

    /// Whether it can take another job. A helper that has ended by itself since the last one is noticed only by
    /// the next job.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.process.is_some()
    }

    /// Gives it a job: a request, and content that is read as the helper takes it
    /// ([`tokio::io::empty`] for none).
    ///
    /// Nothing happens until [`Job::next`] is called. A job that is dropped before its end ends the helper: that
    /// is how a job is called off.
    ///
    /// `A` must not be a type that contains itself or a list of things without a size (`Vec<()>`): their form
    /// lets a few bytes stand for work without an end.
    ///
    /// # Errors
    /// [`Error::RequestTooBig`], after which the helper can still be used, and [`Error::Gone`].
    pub fn job<A, R, C>(&mut self, request: &R, content: C) -> Result<Job<'_, A, C>, Error>
    where
        A: DeserializeOwned,
        R: Serialize,
        C: AsyncRead + Unpin,
    {
        if self.process.is_none() {
            return Err(Error::Gone);
        }
        let talk =
            Talk::new(request, content, &self.limits, self.sources).ok_or(Error::RequestTooBig)?;
        Ok(Job {
            helper: self,
            talk,
            waited: Duration::ZERO,
            is_done: false,
        })
    }

    /// Ends it and waits until it is gone. Dropping it does the same without waiting.
    pub async fn end(mut self) {
        if let Some(process) = self.process.take() {
            process.end().await;
        }
    }
}

/// What a helper gives in the course of a job.
#[derive(Clone, PartialEq, Eq)]
pub enum Event<A> {
    /// An answer.
    Answer(A),
    /// The next piece of the content, never empty.
    Content(Vec<u8>),
}

impl<A> fmt::Debug for Event<A> {
    /// Without what is in it.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Answer(_) => formatter.write_str("Answer(..)"),
            Self::Content(piece) => write!(formatter, "Content({} bytes)", piece.len()),
        }
    }
}

/// A job that is being done.
pub struct Job<'a, A, C> {
    helper: &'a mut Helper,
    talk: Talk<A, C>,
    /// How long [`next`](Self::next) has waited so far.
    waited: Duration,
    is_done: bool,
}

impl<A, C> fmt::Debug for Job<'_, A, C> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Job")
            .field("is_done", &self.is_done)
            .finish_non_exhaustive()
    }
}

/// Adds the time it lived to a sum, however it ends: a caller may drop a waiting `next` again and again.
struct Stopwatch<'a> {
    sum: &'a mut Duration,
    since: Instant,
}

impl Drop for Stopwatch<'_> {
    fn drop(&mut self) {
        *self.sum += self.since.elapsed();
    }
}

impl<A: DeserializeOwned, C: AsyncRead + Unpin> Job<'_, A, C> {
    /// The next answer or piece of content; `None` when the job is done.
    ///
    /// **Content that comes before the end is not finished work.** Whoever must not act on the half of something
    /// waits for the `None`.
    ///
    /// It can be dropped while it waits and called again, in a `select!` for example, and nothing is lost.
    ///
    /// # Errors
    /// Any [`Error`]. The helper has ended then, and every further call gives [`Error::Gone`].
    pub async fn next(&mut self) -> Result<Option<Event<A>>, Error> {
        if self.is_done {
            return Ok(None);
        }
        let limit = self.helper.limits.job;
        let Some(process) = &mut self.helper.process else {
            return Err(Error::Gone);
        };
        let since = Instant::now();
        let room = limit.saturating_sub(self.waited);
        let watch = Stopwatch {
            sum: &mut self.waited,
            since,
        };
        // Without this a helper that always has the next piece ready would never be out of time: an answer that
        // is there is taken before the clock is looked at.
        let result = if room.is_zero() {
            None
        } else {
            tokio::time::timeout(room, self.talk.next(process))
                .await
                .ok()
        };
        drop(watch);
        let failure = match result {
            Some(Ok(Some(event))) => return Ok(Some(event)),
            Some(Ok(None)) => {
                self.is_done = true;
                return Ok(None);
            }
            Some(Err(failure)) => failure,
            None => Failure::Known(Error::TimedOut(limit)),
        };
        // It is taken out only here, and ended even if the caller stops waiting now.
        match self.helper.process.take() {
            Some(process) => Err(finish(process, failure).await),
            None => Err(Error::Gone),
        }
    }
}

impl<A, C> Drop for Job<'_, A, C> {
    fn drop(&mut self) {
        if !self.is_done && self.talk.has_begun() {
            // The helper is in the middle of something. Dropped, it is ended.
            self.helper.process = None;
        }
    }
}

/// Why something with a helper failed, before it is known how the helper ended.
enum Failure {
    /// This is why, whatever becomes of the helper.
    Known(Error),
    /// The helper closed the channel: how it ended tells why.
    Closed,
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Known(error)
    }
}

impl From<Broken> for Failure {
    fn from(broken: Broken) -> Self {
        match broken {
            Broken::Closed => Self::Closed,
            Broken::Lie(lie) => Self::Known(Error::Nonsense(lie)),
        }
    }
}

/// Ends a helper that failed, and says why it did.
async fn finish(process: Process, failure: Failure) -> Error {
    let error = match failure {
        Failure::Known(error) => {
            process.end().await;
            error
        }
        Failure::Closed => match process.ended().await {
            Some(sys::Ended::Forbidden) => Error::BrokeRules,
            Some(sys::Ended::Exhausted) => Error::ComputedTooLong,
            Some(sys::Ended::So(died)) => Error::Died(died),
            None => Error::Died(Died::Silent),
        },
    };
    match &error {
        // Its text is the caller's and may name a file.
        Error::Content(error) => {
            tracing::warn!(kind = ?error.kind(), "content for a helper could not be read; it was ended");
        }
        error => tracing::warn!(%error, "a helper failed and was ended"),
    }
    error
}

/// My-mail's reading side without a process, for the fuzz targets.
#[cfg(any(test, feature = "fuzzing"))]
pub(crate) use listen::fuzzing;
