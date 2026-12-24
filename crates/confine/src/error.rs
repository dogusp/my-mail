//! What can go wrong with a helper, as the caller sees it.

use std::fmt;
use std::io;
use std::time::Duration;

/// Why a helper did not start, or did not finish a job.
///
/// After any of these but [`Error::RequestTooBig`] the helper is ended; the next job needs a new one. No text of
/// an error holds anything from a request or an answer.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The program is not there, or the system did not start it.
    #[error("the helper could not be started: {0}")]
    Start(#[source] io::Error),
    /// The file to be handed over is not a plain file that is open for reading only.
    #[error("only a plain file that is open for reading alone can be handed to the helper")]
    UnfitFile,
    /// The helper could not be locked in, so it did nothing.
    #[error("the helper could not be locked in, so it was not used: {0}")]
    NotConfined(Refusal),
    /// The helper belongs to another version of my-mail: my-mail was updated while it ran.
    #[error("the helper is from another version of my-mail; my-mail has to be started again")]
    OtherVersion,
    /// The time was up, and the helper was ended.
    #[error("the helper was ended after {0:?}")]
    TimedOut(Duration),
    /// The helper used up its processor time ([`Limits::processor`](crate::Limits::processor)), and the system ended
    /// it.
    #[error("the helper used up the processor time it was given")]
    ComputedTooLong,
    /// The helper ended in the middle of its work. Running out of memory looks like this too.
    #[error("the helper ended before it was done: {0}")]
    Died(Died),
    /// The helper tried something that no honest helper does, such as opening a connection or starting a
    /// program, and the system ended it. That is a break-in, or a fault of ours.
    #[error("the helper tried something it may never do, and the system ended it")]
    BrokeRules,
    /// The helper's own code panicked.
    #[error("the helper failed at {0}")]
    Panicked(Place),
    /// The helper said something it may not say.
    #[error("the helper gave an answer that makes no sense: {0}")]
    Nonsense(Lie),
    /// The helper gave more than [`Limits`](crate::Limits) allow.
    #[error("the helper gave more than it may")]
    TooMuch,
    /// The content for the helper is larger than [`Limits`](crate::Limits) allow.
    #[error("there is more content than the helper may be given")]
    ContentTooBig,
    /// The content for the helper could not be read.
    #[error("the content for the helper could not be read: {0}")]
    Content(#[source] io::Error),
    /// The request is larger than [`Limits`](crate::Limits) allow, or has no form that can be sent. The helper has
    /// seen nothing of it and can be used further.
    #[error("the request is too large for the helper")]
    RequestTooBig,
    /// The helper ended after an earlier job.
    #[error("the helper has ended")]
    Gone,
}

/// A source file of a helper's program, as my-mail knows it: a panic may only name one of these.
///
/// ```
/// use my_mail_confine::Source;
///
/// const SOURCES: &[Source] = &[Source::new(file!(), "the text of the file, by include_str!")];
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Source {
    name: &'static str,
    lines: u32,
}

impl Source {
    /// The name as `file!()` gives it inside that file, and its text, of which only the number of lines is kept.
    #[must_use]
    #[allow(clippy::cast_possible_truncation)] // No source file has four thousand million lines.
    pub const fn new(name: &'static str, text: &str) -> Self {
        let text = text.as_bytes();
        let (mut at, mut lines) = (0_usize, 1_usize);
        while at < text.len() {
            if text[at] == b'\n' {
                lines += 1;
            }
            at += 1;
        }
        Self {
            name,
            lines: lines as u32,
        }
    }
}

/// Where a helper panicked. It never holds a word from the helper: one that was taken over could say anything
/// there, a passphrase for example, and this ends up in the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Place {
    /// In one of the files my-mail [knows](crate::Program::with_sources), at a line that is in it.
    At {
        /// The file, by our own name for it.
        file: &'static str,
        /// The line.
        line: u32,
    },
    /// In a library, or the helper did not tell the truth.
    Elsewhere,
}

impl Place {
    /// Looks up what a helper said. The names of folders may be parted by either sign: a compiler for Windows writes the
    /// other one.
    pub(crate) fn find(said: &[u8], sources: &'static [Source]) -> Self {
        sources
            .iter()
            .find_map(|source| {
                let (file, line) = said.split_at_checked(source.name.len())?;
                let is_it = std::iter::zip(file, source.name.bytes())
                    .all(|(said, known)| *said == known || (*said == b'\\' && known == b'/'));
                let line = line.strip_prefix(b":").filter(|_| is_it)?;
                let line: u32 = std::str::from_utf8(line).ok()?.parse().ok()?;
                (1..=source.lines).contains(&line).then_some(Self::At {
                    file: source.name,
                    line,
                })
            })
            .unwrap_or(Self::Elsewhere)
    }
}

impl fmt::Display for Place {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::At { file, line } => write!(formatter, "{file}:{line}"),
            Self::Elsewhere => formatter.write_str("a place my-mail does not know"),
        }
    }
}

/// How a helper ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Died {
    /// By itself, with this code.
    Code(i32),
    /// By this signal.
    Signal(i32),
    /// It closed the channel but went on, and had to be ended.
    Silent,
}

impl fmt::Display for Died {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Code(code) => write!(formatter, "code {code}"),
            Self::Signal(signal) => write!(formatter, "signal {signal}"),
            Self::Silent => formatter.write_str("it closed the channel"),
        }
    }
}

/// What a helper said that it may not say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Lie {
    /// There is no message of this kind, or not at this moment.
    #[error("a message that does not belong there")]
    OutOfPlace,
    /// Longer than its kind may be, or shorter.
    #[error("a message of a size it cannot have")]
    Size,
    /// The answer cannot be read as what was asked for.
    #[error("an answer in the wrong form")]
    Form,
    /// It was done before it had been given everything.
    #[error("an end before the content's end")]
    TooSoon,
}

/// What a system did not let the helper do to lock itself in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refusal {
    /// What was being done.
    pub step: Step,
    /// The system's error number, 0 if there is none.
    pub code: i32,
}

/// The parts of locking a helper in. Without any one of them it does not run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Step {
    /// my-mail has no way to do it on this system yet.
    System,
    /// No core dumps, no debugger.
    Memory,
    /// Everything that my-mail had open is closed.
    Handles,
    /// Limits on memory, processor time, files, processes and signals.
    Limits,
    /// The files and the network taken away by the kernel's access control (Linux: Landlock; Windows: the container and
    /// the token). A kernel that does
    /// not have it is no reason to refuse ([`Confinement::files`](crate::Confinement::files)); one that has it and
    /// fails is.
    Access,
    /// The list of system calls that are left (Linux: seccomp); what a process does without from its start (Windows).
    Calls,
    /// What ends the helper when my-mail is gone.
    Watch,
    /// The attempts to use what was taken away, each of which has to fail the way its own lock makes it fail.
    Proof,
}

impl Step {
    /// All of them, in the order of their numbers on the channel, which start at 1.
    pub(crate) const ALL: [Self; 8] = [
        Self::System,
        Self::Memory,
        Self::Handles,
        Self::Limits,
        Self::Access,
        Self::Calls,
        Self::Watch,
        Self::Proof,
    ];
}

impl fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self.step {
            Step::System => "my-mail cannot do that on this system yet",
            Step::Memory => "its memory could not be kept from others",
            Step::Handles => "what my-mail has open could not be closed in it",
            Step::Limits => "its limits could not be set",
            Step::Access => "files and network could not be taken away from it",
            Step::Calls => "calls into the system could not be taken away from it",
            Step::Watch => "nothing would have ended it after my-mail",
            Step::Proof => "a lock said that it holds, and did not",
        })?;
        if self.code != 0 {
            write!(formatter, " (system error {})", self.code)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCES: &[Source] = &[
        Source::new("src/a.rs", "one\ntwo\nthree"),
        Source::new("src/b.rs", ""),
    ];

    #[test]
    fn only_a_line_of_a_known_file_is_a_place() {
        let at = |file, line| Place::At { file, line };
        for (said, place) in [
            ("src/a.rs:1", at("src/a.rs", 1)),
            ("src/a.rs:3", at("src/a.rs", 3)),
            ("src/b.rs:1", at("src/b.rs", 1)),
            // As the compiler writes it on Windows, where both may stand in one path.
            (r"src\a.rs:2", at("src/a.rs", 2)),
            (r"src\a.rs:4", Place::Elsewhere),
            (r"src\\a.rs:2", Place::Elsewhere),
            ("src/a.rs:0", Place::Elsewhere),
            ("src/a.rs:4", Place::Elsewhere),
            ("src/b.rs:2", Place::Elsewhere),
            ("src/a.rs:99999999999", Place::Elsewhere),
            ("src/a.rs:", Place::Elsewhere),
            ("src/a.rs", Place::Elsewhere),
            ("src/a.rs:1 hunter2", Place::Elsewhere),
            ("/src/a.rs:1", Place::Elsewhere),
            ("src/c.rs:1", Place::Elsewhere),
            ("", Place::Elsewhere),
        ] {
            assert_eq!(Place::find(said.as_bytes(), SOURCES), place, "{said}");
        }
        assert_eq!(Place::find(b"src/a.rs:\xff", SOURCES), Place::Elsewhere);
        assert_eq!(Place::find(b"src/a.rs:1", &[]), Place::Elsewhere);
        assert_eq!(at("src/a.rs", 2).to_string(), "src/a.rs:2");
    }
}
