//! Reading what a helper says.

use tokio::io::{AsyncRead, AsyncReadExt};

use crate::error::Lie;
use crate::secret::Secret;
use crate::wire::{Frame, From, HEAD, Head};

/// Why nothing more can be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Broken {
    /// The other end is closed.
    Closed,
    /// What came is no frame a helper may send.
    Lie(Lie),
}

/// Puts frames together, however small the pieces are that they come in. What has come stays when a waiting
/// [`next`](Self::next) is dropped.
#[derive(Default)]
pub(super) struct Reader {
    head: [u8; HEAD],
    have: usize,
    body: Option<(Head, Secret)>,
}

impl Reader {
    /// The next frame. `message` is the size an answer may have.
    pub(super) async fn next(
        &mut self,
        input: &mut (impl AsyncRead + Unpin),
        message: u32,
    ) -> Result<Frame, Broken> {
        loop {
            if self.body.is_none() && self.have == HEAD {
                let head = Head::read(self.head, From::Helper, message).map_err(Broken::Lie)?;
                self.body = Some((head, head.room()));
                self.have = 0;
            }
            let room = match &mut self.body {
                Some((_, body)) => &mut body[self.have..],
                None => &mut self.head[self.have..],
            };
            if room.is_empty() {
                // Only a body that is complete has no room.
                self.have = 0;
                let (head, body) = self.body.take().ok_or(Broken::Closed)?;
                return Ok(Frame {
                    kind: head.kind,
                    body,
                });
            }
            // An error and the end are the same here: what counts is how the process ended.
            match input.read(room).await {
                Ok(0) | Err(_) => return Err(Broken::Closed),
                Ok(count) => self.have += count,
            }
        }
    }
}

#[cfg(any(test, feature = "fuzzing"))]
pub(crate) mod fuzzing {
    use serde::Serialize;
    use serde::de::DeserializeOwned;
    use tokio::io::{AsyncRead, AsyncWrite};

    use super::super::Failure;
    use super::super::talk::Talk;
    use super::Reader;
    use crate::{Error, Event, Limits};

    /// How a job ended without a process.
    #[derive(Debug)]
    pub enum Outcome {
        /// It was done.
        Done,
        /// The channel ended too early.
        Closed,
        /// It failed for this reason.
        Failed(Error),
    }

    /// Does one job with whatever `from` says, and hands every event to `heard`.
    pub async fn listen<A: DeserializeOwned, R: Serialize>(
        request: &R,
        content: impl AsyncRead + Unpin,
        mut from: impl AsyncRead + Unpin,
        mut to: impl AsyncWrite + Unpin,
        limits: &Limits,
        mut heard: impl FnMut(Event<A>),
    ) -> Outcome {
        let Some(mut talk) = Talk::new(request, content, limits, &[]) else {
            return Outcome::Failed(Error::RequestTooBig);
        };
        let mut reader = Reader::default();
        loop {
            match talk.step(&mut reader, &mut from, &mut to).await {
                Ok(Some(event)) => heard(event),
                Ok(None) => return Outcome::Done,
                Err(Failure::Closed) => return Outcome::Closed,
                Err(Failure::Known(error)) => return Outcome::Failed(error),
            }
        }
    }
}
