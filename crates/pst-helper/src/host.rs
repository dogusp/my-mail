//! my-mail's side: one file, and as many processes to read it as it takes.

use std::fmt;
use std::fs::File;
use std::io::{self, SeekFrom};
use std::path::PathBuf;
use std::time::Duration;

use my_mail_confine::{Event, Helper, Limits, Program, Secret};
use my_mail_model::Timestamp;
use my_mail_pst::{Contents, FolderId, ItemKind, Loss, MessageError, MessageId, PstError};
use tokio::io::{AsyncSeek, AsyncSeekExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::time::Instant;

use crate::check::{self, Content, Listing, Once, Survey, Task, Whole};
use crate::error::{Cause, Error, Lie};
use crate::pace::Pace;
use crate::protocol::{Answer, MOST_ENTRIES, NotRead, NotWritten, Request};

/// The name of the program, which stands beside my-mail in every package.
const PROGRAM: &str = "my-mail-pst";
/// How many places one after the other may end a process, before the file is given up.
const MOST_ENDS: u32 = 50;
/// How often a process is started anew because it ended before it was asked for anything.
const MOST_STARTS: u32 = 3;
/// All answers to one question. A hundred thousand folders with the longest names are the most there can be.
const ANSWERS: u64 = 224 * 1024 * 1024;
/// A message takes at least so many bytes of the file: its line in the list of all of them.
const SMALLEST: u64 = 16;
/// How many more messages than that all lists together may give, and how often a list may give none and say that there are
/// more. The reader does that when it had to search a damaged file for a long time.
const MORE_ITEMS: u64 = 1000;
const MOST_PAUSES: u32 = 10_000;
/// The bytes of a password. Outlook takes 15 characters.
const MAX_PASSWORD: usize = 1000;

/// What the caller knows better than the file, and how much one process may use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// The code page of old texts, and how much may come out. The total holds for the file, however many processes
    /// it takes.
    pub reading: my_mail_pst::Options,
    /// The memory of a process, in bytes.
    pub memory: u64,
    /// The time for one question, such as one message; for large ones, and for going through a large damaged file,
    /// there is more.
    pub question: Duration,
    /// The program, if it is not the one beside my-mail.
    pub program: Option<PathBuf>,
}

impl Default for Options {
    /// 1 GiB of memory and a minute.
    fn default() -> Self {
        Self {
            reading: my_mail_pst::Options::default(),
            memory: 1024 * 1024 * 1024,
            question: Duration::from_mins(1),
            program: None,
        }
    }
}

/// A message in a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item {
    /// Its number.
    pub id: MessageId,
    /// When it came, or was sent.
    pub date: Option<Timestamp>,
    /// How large it is, about; as the file says.
    pub size: Option<u64>,
    /// What it is: [`PstFile::write_message`] writes mail, [`PstFile::write_item`] appointments and contacts.
    pub kind: ItemKind,
}

/// Some messages of a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct List {
    /// In the order of their numbers. It can be empty and there are more all the same.
    pub items: Vec<Item>,
    /// The number to go on after. `None`: that was the end of the folder.
    pub next: Option<MessageId>,
}

/// What became of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// The date to file it under.
    pub date: Option<Timestamp>,
    /// Whether it was read.
    pub is_read: bool,
    /// Whether it never was sent.
    pub is_draft: bool,
    /// Whether it had no number (`Message-ID`) and got one.
    pub has_made_number: bool,
    /// How many bytes it has.
    pub size: u64,
    /// What is missing.
    pub losses: Vec<Loss>,
}

/// What became of an appointment or a contact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thing {
    /// Which of the two it is.
    pub kind: ItemKind,
    /// How many bytes it has.
    pub size: u64,
    /// What is missing.
    pub losses: Vec<Loss>,
}

/// An Outlook data file, read by a process that can do nothing else.
///
/// Everything here has to run inside a Tokio runtime with its clock and its input and output switched on. A call
/// that is dropped before its end ends the process, and the next call starts another. Dropping the [`PstFile`] ends
/// it as well.
pub struct PstFile {
    file: File,
    /// How large it was when it was opened.
    size: u64,
    options: Options,
    about: my_mail_pst::About,
    helper: Option<Running>,
    /// The right one, for the next process.
    password: Option<Secret>,
    /// Whether the folders were asked for, so that the next process has to go through them as well.
    is_surveyed: bool,
    /// How many places ended a process, without one that did not.
    ends: u32,
    /// How many messages are asked for one by one, because the process ended over one of them.
    careful: u32,
    /// What may still come out.
    left: u64,
    /// What the lists gave since the folders were asked for: messages, and answers without one that was not the end.
    listed: u64,
    pauses: u32,
}

impl fmt::Debug for PstFile {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PstFile")
            .field("size", &self.size)
            .field("about", &self.about)
            .field("helper", &self.helper)
            .field("ends", &self.ends)
            .finish_non_exhaustive()
    }
}

/// A process that is ready.
#[derive(Debug)]
struct Running {
    helper: Helper,
    pace: Pace,
    /// Whether it has done something since it was ready.
    is_used: bool,
}

/// Why a question was not answered.
enum Failure {
    /// The process is gone.
    Ended(Cause),
    /// What came could not be written where it goes. The process is gone too.
    Output(io::Error),
    /// More came out of the file than may in all ([`my_mail_pst::Limits::total`]). The process should have said so itself, and is gone.
    Total,
}

impl<E: Into<Cause>> From<E> for Failure {
    fn from(cause: E) -> Self {
        Self::Ended(cause.into())
    }
}

impl PstFile {
    /// Opens a file that is open for reading only. It is read from its beginning, wherever `file` stands; the file
    /// is never changed.
    ///
    /// If [`about`](Self::about) says that it wants a password, [`unlock`](Self::unlock) comes next.
    ///
    /// # Errors
    /// [`Error::File`] if it is no such file, [`Error::Stopped`] if a process ended on it, and [`Error::NotHere`].
    pub async fn open(file: File, options: Options) -> Result<Self, Error> {
        let size = file.metadata().map_err(PstError::Read)?.len();
        let left = options.reading.limits.total;
        let mut this = Self {
            file,
            size,
            options,
            about: my_mail_pst::About::default(),
            helper: None,
            password: None,
            is_surveyed: false,
            ends: 0,
            careful: 0,
            left,
            listed: 0,
            pauses: 0,
        };
        this.start().await?;
        Ok(this)
    }

    /// What is known of the file.
    #[must_use]
    pub const fn about(&self) -> my_mail_pst::About {
        self.about
    }

    /// Tries a password, and says whether it is the right one. A file without one takes any.
    ///
    /// # Errors
    /// As [`contents`](Self::contents).
    pub async fn unlock(&mut self, password: &str) -> Result<bool, Error> {
        if password.len() > MAX_PASSWORD {
            return Ok(!self.about.has_password);
        }
        self.ready().await?;
        let result = self.unlock_with(Secret::from(password.as_bytes())).await;
        let is_right = self.settle(result)?;
        if is_right {
            self.password = Some(Secret::from(password.as_bytes()));
        }
        Ok(is_right)
    }

    /// What is in the file.
    ///
    /// # Errors
    /// [`Error::File`]; [`Error::Stopped`] and [`Error::GivenUp`] if the process ends over it, and then nothing can be
    /// read; [`Error::NotHere`] if none can be started.
    pub async fn contents(&mut self) -> Result<Contents, Error> {
        self.ready().await?;
        let result = self.ask(&Request::Contents, Survey::default()).await;
        let contents = self.settle(result)?.map_err(PstError::from)?;
        self.is_surveyed = true;
        (self.listed, self.pauses) = (0, 0);
        Ok(contents)
    }

    /// Messages of a folder after a number, in the order of their numbers: some hundred, or what a second gives. After
    /// each call of [`contents`](Self::contents) all folders can be gone through once: more than the file can hold is
    /// not given.
    ///
    /// # Errors
    /// [`Error::Stopped`] when the process ended while it looked for the *next* message: what is left of this folder is
    /// lost. The others as with [`contents`](Self::contents).
    pub async fn list(
        &mut self,
        folder: FolderId,
        after: Option<MessageId>,
    ) -> Result<List, Error> {
        loop {
            let most = if self.careful > 0 { 1 } else { MOST_ENTRIES };
            let is_used = self.ready().await?;
            let request = Request::List {
                folder,
                after,
                most,
            };
            let result = self.ask(&request, Listing::new(after, most)).await;
            if let Ok(Ok((entries, next))) = &result {
                self.listed += entries.len() as u64;
                self.pauses += u32::from(entries.is_empty() && next.is_some());
                if self.listed > self.size / SMALLEST + MORE_ITEMS || self.pauses > MOST_PAUSES {
                    // It would go on for ever.
                    if let Some(running) = self.helper.take() {
                        running.helper.end().await;
                    }
                    return self.settle(Err(Lie::TooMany.into()));
                }
            }
            // What comes before the message that ended it is saved by asking for one at a time.
            if matches!(result, Err(Failure::Ended(_))) && (is_used || most > 1) {
                tracing::debug!("the list is asked for again, one message at a time");
                self.careful = MOST_ENTRIES;
                continue;
            }
            self.careful = self.careful.saturating_sub(1);
            let (entries, next) = self.settle(result)?.map_err(PstError::from)?;
            let item = |entry: crate::protocol::Entry| Item {
                id: entry.id,
                date: entry.date.map(Timestamp::from_unix_millis),
                size: entry.size,
                kind: entry.kind,
            };
            let items = entries.into_iter().map(item).collect();
            return Ok(List { items, next });
        }
    }

    /// Writes a message to `out`, from where that is. When it is done, `out` is behind the message.
    ///
    /// The total of [`Options::reading`] is counted here too, whatever the process says: beyond it nothing is asked for any more, and
    /// everything is [`MessageError::TotalReached`].
    ///
    /// After any error, what was written is of no use. `out` may then also hold more bytes behind where the next
    /// message ends.
    ///
    /// # Errors
    /// [`Error::Message`] if it does not come out; [`Error::Stopped`] if the process ended over it: the next message
    /// can be asked for after both. [`Error::GivenUp`] and [`Error::NotHere`] hold for all others too.
    pub async fn write_message<O>(&mut self, id: MessageId, out: &mut O) -> Result<Message, Error>
    where
        O: AsyncWrite + AsyncSeek + Unpin,
    {
        let task = Content::default;
        self.write(&Request::Message(id), task, out).await.map(told)
    }

    /// Writes an appointment as iCalendar, or a contact or a list of contacts as vCard, to `out`, from where that is. What is
    /// in the text is a stranger's: `crates/ical` reads it. The rest is as with [`write_message`](Self::write_message).
    ///
    /// # Errors
    /// As with [`write_message`](Self::write_message); [`MessageError::NoItem`] for what is neither.
    pub async fn write_item<O>(&mut self, id: MessageId, out: &mut O) -> Result<Thing, Error>
    where
        O: AsyncWrite + AsyncSeek + Unpin,
    {
        let task = check::Thing::default;
        let (kind, whole) = self.write(&Request::Item(id), task, out).await?;
        Ok(Thing {
            kind,
            size: whole.size,
            losses: whole.losses,
        })
    }

    /// Lets the process write something, once more in a new one if it may have died of what it did before.
    async fn write<T, D, O>(
        &mut self,
        request: &Request,
        task: impl Fn() -> T,
        out: &mut O,
    ) -> Result<D, Error>
    where
        T: Task<Done = Result<D, NotWritten>>,
        O: AsyncWrite + AsyncSeek + Unpin,
    {
        let start = out
            .stream_position()
            .await
            .map_err(|error| Error::Message(MessageError::Output(error)))?;
        loop {
            if self.left == 0 {
                return Err(MessageError::TotalReached.into());
            }
            let is_used = self.ready().await?;
            let mut into = Place { out, start };
            let result = self.ask_into(request, task(), &mut into).await;
            // It may have died of what it did before, and not of this message. Time is counted for each alone.
            let is_slow = matches!(
                &result,
                Err(Failure::Ended(Cause::Ended(
                    my_mail_confine::Error::TimedOut(_)
                )))
            );
            if is_used && !is_slow && matches!(result, Err(Failure::Ended(_))) {
                tracing::debug!("it is asked for again in a new process");
                rewind(out, start).await?;
                continue;
            }
            return self
                .settle(result)?
                .map_err(|error| MessageError::from(error).into());
        }
    }

    /// Ends the process and waits until it is gone. Dropping does the same without waiting.
    pub async fn close(mut self) {
        if let Some(running) = self.helper.take() {
            running.helper.end().await;
        }
    }

    /// Counts how a question ended, and says it to the caller.
    fn settle<T>(&mut self, result: Result<T, Failure>) -> Result<T, Error> {
        match result {
            Ok(done) => {
                self.ends = 0;
                Ok(done)
            }
            Err(Failure::Output(error)) => Err(MessageError::Output(error).into()),
            Err(Failure::Total) => Err(MessageError::TotalReached.into()),
            Err(Failure::Ended(cause)) => {
                self.ends += 1;
                if self.ends >= MOST_ENDS {
                    return Err(Error::GivenUp);
                }
                Err(Error::Stopped(cause))
            }
        }
    }

    /// Makes sure that there is a process that has the file open. Returns whether it has done something before.
    async fn ready(&mut self) -> Result<bool, Error> {
        if self.ends >= MOST_ENDS {
            return Err(Error::GivenUp);
        }
        if let Some(running) = &self.helper
            && running.helper.is_running()
        {
            return Ok(running.is_used);
        }
        let mut starts = 1;
        loop {
            match self.start().await {
                // It was open before, so it is not the file that is at fault, or not always.
                Err(Error::Stopped(cause)) if starts < MOST_STARTS => {
                    tracing::warn!(%cause, "the process that reads the file ended at once");
                    starts += 1;
                }
                Err(Error::Stopped(_)) => return Err(Error::GivenUp),
                other => return other.map(|()| false),
            }
        }
    }

    /// Starts a process and brings it to where the last one was.
    async fn start(&mut self) -> Result<(), Error> {
        self.helper = None;
        let program = match &self.options.program {
            Some(path) => Program::at(path),
            None => Program::beside_this_one(PROGRAM)
                .map_err(|error| Error::NotHere(my_mail_confine::Error::Start(error)))?,
        };
        let program = program.with_file(&self.file).map_err(Error::NotHere)?;
        let reading = self.options.reading;
        let message = reading.limits.message;
        let pace = Pace::new(self.options.question, self.size);
        let limits = limits(&self.options, pace, self.size);
        let helper = Helper::start(program, limits)
            .await
            .map_err(Error::NotHere)?;
        self.helper = Some(Running {
            helper,
            pace,
            is_used: false,
        });

        let request = Request::Open {
            code_page: reading.code_page,
            message,
            total: self.left,
        };
        let opened = Once::new(|answer| match answer {
            Answer::Opened {
                is_working_copy,
                has_password,
                is_cut_off,
            } => {
                let mut about = my_mail_pst::About::default();
                about.is_working_copy = is_working_copy;
                about.has_password = has_password;
                about.is_cut_off = is_cut_off;
                Some(Ok(about))
            }
            Answer::NotRead(error) => Some(Err(error)),
            _ => None,
        });
        let about = self.ask(&request, opened).await.map_err(stopped)?;
        self.about = about.map_err(PstError::from)?;
        if let Some(password) = &self.password {
            let again = Secret::from(&**password);
            if !self.unlock_with(again).await.map_err(stopped)? {
                self.helper = None;
                return Err(Error::Stopped(Lie::Otherwise.into()));
            }
        }
        if self.is_surveyed {
            let ready = Once::new(|answer| match answer {
                Answer::Ready => Some(Ok(())),
                Answer::NotRead(error) => Some(Err(error)),
                _ => None,
            });
            let ready: Result<(), NotRead> =
                self.ask(&Request::Prepare, ready).await.map_err(stopped)?;
            ready.map_err(PstError::from)?;
        }
        if let Some(running) = &mut self.helper {
            running.is_used = false;
        }
        Ok(())
    }

    async fn unlock_with(&mut self, password: Secret) -> Result<bool, Failure> {
        let unlocked = Once::new(|answer| match answer {
            Answer::Unlocked(is_right) => Some(is_right),
            _ => None,
        });
        self.ask(&Request::Unlock(password), unlocked).await
    }

    /// Asks something that has no content as its answer.
    async fn ask<T: Task>(&mut self, request: &Request, task: T) -> Result<T::Done, Failure> {
        let mut out = io::Cursor::new(Vec::new());
        let mut into = Place {
            out: &mut out,
            start: 0,
        };
        self.ask_into(request, task, &mut into).await
    }

    /// Asks, checks every answer, and puts the content where it goes. When it fails, the process is gone.
    async fn ask_into<T: Task, O: AsyncWrite + AsyncSeek + Unpin>(
        &mut self,
        request: &Request,
        task: T,
        into: &mut Place<'_, O>,
    ) -> Result<T::Done, Failure> {
        let mut running = self.helper.take().ok_or(my_mail_confine::Error::Gone)?;
        let mut bytes = 0;
        // Taken out: a call that is dropped here takes the process with it.
        let result = running
            .ask(request, task, into, self.left, &mut bytes)
            .await;
        self.left = self.left.saturating_sub(bytes);
        running.is_used = true;
        match result {
            Ok(done) => {
                self.helper = Some(running);
                Ok(done)
            }
            Err(failure) => {
                if let Failure::Ended(cause) = &failure {
                    tracing::warn!(%cause, ?request, "the process that reads the file ended");
                }
                if matches!(failure, Failure::Total) {
                    tracing::warn!("more came out of the file than may in all");
                }
                running.helper.end().await;
                Err(failure)
            }
        }
    }
}

impl Running {
    async fn ask<T: Task, O: AsyncWrite + AsyncSeek + Unpin>(
        &mut self,
        request: &Request,
        mut task: T,
        into: &mut Place<'_, O>,
        most: u64,
        bytes: &mut u64,
    ) -> Result<T::Done, Failure> {
        let mut job = self
            .helper
            .job::<Answer, _, _>(request, tokio::io::empty())?;
        // Only the time the program needs counts, not what writing it takes here.
        let mut took = Duration::ZERO;
        loop {
            let allowed = self.pace.allowed(*bytes);
            let since = Instant::now();
            let event = tokio::time::timeout(allowed.saturating_sub(took), job.next()).await;
            took += since.elapsed();
            let event = event.map_err(|_| my_mail_confine::Error::TimedOut(allowed))??;
            match event {
                Some(Event::Content(piece)) => {
                    task.content(piece.len())?;
                    *bytes += piece.len() as u64;
                    if *bytes > most {
                        return Err(Failure::Total);
                    }
                    into.out.write_all(&piece).await.map_err(Failure::Output)?;
                }
                Some(Event::Answer(answer)) => {
                    task.answer(answer)?;
                    if let Some((at, patch)) = task.patch() {
                        into.patch(at, &patch).await.map_err(Failure::Output)?;
                    }
                }
                None => break,
            }
        }
        self.pace.spend(took, *bytes);
        into.out.flush().await.map_err(Failure::Output)?;
        Ok(task.done()?)
    }
}

/// What a process may use for a file of this size.
fn limits(options: &Options, pace: Pace, size: u64) -> Limits {
    let message = options.reading.limits.message;
    let limits = Limits {
        memory: options.memory,
        job: pace.longest(message),
        answers: ANSWERS,
        content_in: 0,
        content_out: message,
        ..Limits::default()
    };
    // It may go through the file several times: the list, the messages, and a search if it is damaged.
    limits.for_work(size)
}

/// Where the content goes.
struct Place<'a, O> {
    out: &'a mut O,
    /// Where the message begins in it.
    start: u64,
}

impl<O: AsyncWrite + AsyncSeek + Unpin> Place<'_, O> {
    /// Puts bytes in place of others. That they are in the message was checked.
    async fn patch(&mut self, at: u64, bytes: &[u8]) -> io::Result<()> {
        let end = self.out.stream_position().await?;
        let place = self
            .start
            .checked_add(at)
            .ok_or(io::ErrorKind::InvalidInput)?;
        self.out.seek(SeekFrom::Start(place)).await?;
        self.out.write_all(bytes).await?;
        self.out.seek(SeekFrom::Start(end)).await?;
        Ok(())
    }
}

/// Goes back to where the message began.
async fn rewind<O: AsyncSeek + Unpin>(out: &mut O, start: u64) -> Result<(), Error> {
    out.seek(SeekFrom::Start(start))
        .await
        .map_err(MessageError::Output)?;
    Ok(())
}

/// A process that ended while it was brought to where the last one was.
fn stopped(failure: Failure) -> Error {
    match failure {
        Failure::Ended(cause) => Error::Stopped(cause),
        // Nothing is written then.
        Failure::Output(error) => MessageError::Output(error).into(),
        Failure::Total => MessageError::TotalReached.into(),
    }
}

fn told(whole: Whole) -> Message {
    Message {
        date: whole.date.map(Timestamp::from_unix_millis),
        is_read: whole.is_read,
        is_draft: whole.is_draft,
        has_made_number: whole.has_made_number,
        size: whole.size,
        losses: whole.losses,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_file_may_take_more_work() {
        let options = Options::default();
        let of = |size| limits(&options, Pace::new(options.question, size), size);
        let (small, large) = (of(0), of(1 << 30));
        assert_eq!(large.processor, small.processor + Duration::from_secs(1024));
        assert!(large.job > small.job);
        assert_eq!(small.memory, options.memory);
        assert_eq!(small.content_out, options.reading.limits.message);
    }
}
