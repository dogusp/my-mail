//! Inside the program: the reader (`crates/pst`), answering one question after the other.

use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use my_mail_confine::helper::{self, Input, Output, Serve};
use my_mail_model::Timestamp;
use my_mail_pst::{
    Contents, FolderId, Limits, Loss, MessageError, MessageId, Options, Patch, Pst, PstError, Step,
    Written,
};

use crate::protocol::{Answer, Entry, FOLDERS, LOSSES, MOST_ENTRIES, NotRead, NotWritten, Request};

/// After this long a list is sent as far as it is, so that my-mail can show how far it is and can stop.
const LIST_TIME: Duration = Duration::from_secs(1);

/// The program `my-mail-pst`, all of it: locks the process in, and answers until my-mail closes the channel.
pub fn run() -> ExitCode {
    helper::run(|file: Option<File>| Reader::new(file))
}

/// The file, before and after it is open.
#[derive(Debug)]
pub struct Reader<R> {
    file: Option<R>,
    pst: Option<Pst<R>>,
}

impl<R: Read + Seek> Reader<R> {
    /// Reads this file, when it is asked to.
    pub const fn new(file: Option<R>) -> Self {
        Self { file, pst: None }
    }

    fn open(&mut self, options: Options) -> Result<Answer, PstError> {
        // my-mail always hands a file over, and asks once.
        let file = self.file.take().ok_or_else(no_file)?;
        let pst = Pst::open(file, options)?;
        let about = pst.about();
        self.pst = Some(pst);
        Ok(Answer::Opened {
            is_working_copy: about.is_working_copy,
            has_password: about.has_password,
            is_cut_off: about.is_cut_off,
        })
    }

    fn pst(&mut self) -> Result<&mut Pst<R>, PstError> {
        self.pst.as_mut().ok_or_else(no_file)
    }

    fn list(
        &mut self,
        folder: FolderId,
        after: Option<MessageId>,
        most: u32,
    ) -> Result<Answer, PstError> {
        let pst = self.pst()?;
        let most = usize::try_from(most.min(MOST_ENTRIES)).unwrap_or(1);
        collect(after, most, LIST_TIME, |after| {
            pst.next_message(folder, after)
        })
    }
}

/// Messages one after the other, until there are enough, or the time is up, or there are no more.
fn collect(
    mut after: Option<MessageId>,
    most: usize,
    time: Duration,
    mut next_message: impl FnMut(Option<MessageId>) -> Result<Step, PstError>,
) -> Result<Answer, PstError> {
    let since = Instant::now();
    let mut entries = Vec::new();
    while entries.len() < most {
        match next_message(after) {
            Ok(Step::Message(entry)) => {
                after = Some(entry.id);
                entries.push(Entry {
                    id: entry.id,
                    date: entry.date.map(Timestamp::unix_millis),
                    size: entry.size,
                    kind: entry.kind,
                });
            }
            Ok(Step::Pause(at)) => {
                after = Some(at);
                break;
            }
            Ok(Step::End) => {
                let next = None;
                return Ok(Answer::Entries { entries, next });
            }
            Err(error) if entries.is_empty() => return Err(error),
            // What was found is told first. Asked for the next one, it says this again.
            Err(_) => break,
        }
        if since.elapsed() >= time {
            break;
        }
    }
    let next = after;
    Ok(Answer::Entries { entries, next })
}

impl<R: Read + Seek> Serve for Reader<R> {
    type Request = Request;
    type Answer = Answer;

    fn serve(
        &mut self,
        request: Request,
        _input: &mut Input<'_>,
        output: &mut Output<'_, Answer>,
    ) -> io::Result<()> {
        let answer = match request {
            Request::Open {
                code_page,
                message,
                total,
            } => self.open(Options {
                code_page,
                limits: Limits { message, total },
            }),
            Request::Unlock(password) => self.pst().map(|pst| {
                let password = std::str::from_utf8(&password);
                Answer::Unlocked(password.is_ok_and(|password| pst.unlock(password)))
            }),
            Request::Contents => match self.pst().and_then(Pst::contents) {
                Ok(contents) => return tell(contents, output),
                Err(error) => Err(error),
            },
            Request::Prepare => self
                .pst()
                .and_then(|pst| pst.contents().map(|_| Answer::Ready)),
            Request::List {
                folder,
                after,
                most,
            } => self.list(folder, after, most),
            Request::Message(message) => {
                return match self.pst() {
                    Ok(pst) => write(pst, message, output),
                    Err(_) => output.answer(&Answer::NotWritten(NotWritten::PasswordNeeded)),
                };
            }
            Request::Item(item) => {
                return match self.pst() {
                    Ok(pst) => write_item(pst, item, output),
                    Err(_) => output.answer(&Answer::NotWritten(NotWritten::PasswordNeeded)),
                };
            }
        };
        output.answer(&answer.unwrap_or_else(|error| Answer::NotRead(NotRead::from(&error))))
    }
}

fn no_file() -> PstError {
    PstError::Read(io::ErrorKind::NotFound.into())
}

/// Sends the folders.
fn tell(contents: Contents, output: &mut Output<'_, Answer>) -> io::Result<()> {
    let mut folders = contents.folders.into_iter();
    loop {
        let some = folders.by_ref().take(FOLDERS).collect::<Vec<_>>();
        if some.is_empty() {
            break;
        }
        output.answer(&Answer::Folders(some))?;
    }
    output.answer(&Answer::Contents {
        left_out: contents.left_out,
        is_damaged: contents.is_damaged,
        is_complete: contents.is_complete,
    })
}

/// Sends a message.
fn write<R: Read + Seek>(
    pst: &mut Pst<R>,
    message: MessageId,
    output: &mut Output<'_, Answer>,
) -> io::Result<()> {
    let written = match pst.write_message(message, &mut Sender(output)) {
        Ok(written) => written,
        Err(error) => return refuse(error, output),
    };
    let Written {
        date,
        is_read,
        is_draft,
        has_made_number,
        size,
        losses,
        ..
    } = written;
    tell_losses(losses, output)?;
    output.answer(&Answer::Written {
        date: date.map(Timestamp::unix_millis),
        is_read,
        is_draft,
        has_made_number,
        size,
    })
}

/// Sends an appointment or a contact.
fn write_item<R: Read + Seek>(
    pst: &mut Pst<R>,
    item: MessageId,
    output: &mut Output<'_, Answer>,
) -> io::Result<()> {
    let written = match pst.write_item(item, &mut Sender(output)) {
        Ok(written) => written,
        Err(error) => return refuse(error, output),
    };
    tell_losses(written.losses, output)?;
    output.answer(&Answer::ItemWritten {
        kind: written.kind,
        size: written.size,
    })
}

/// Says why something was not written.
fn refuse(error: MessageError, output: &mut Output<'_, Answer>) -> io::Result<()> {
    match NotWritten::of(&error) {
        Some(error) => output.answer(&Answer::NotWritten(error)),
        None => Err(io::Error::other(error)),
    }
}

/// Sends what is missing.
fn tell_losses(losses: Vec<Loss>, output: &mut Output<'_, Answer>) -> io::Result<()> {
    let mut losses = losses.into_iter();
    loop {
        let some = losses.by_ref().take(LOSSES).collect::<Vec<_>>();
        if some.is_empty() {
            return Ok(());
        }
        output.answer(&Answer::Losses(some))?;
    }
}

/// Sends the content on. What was sent cannot be changed here any more, so a change is sent after it.
struct Sender<'a, 'b>(&'a mut Output<'b, Answer>);

impl Write for Sender<'_, '_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl my_mail_pst::Output for Sender<'_, '_> {
    fn patch(&mut self, patch: Patch<'_>) -> io::Result<()> {
        self.0.answer(&Answer::Patch {
            at: patch.at,
            size: patch.size,
            bytes: patch.bytes.to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use my_mail_pst::ItemKind;

    use super::*;

    /// Ten messages, and what is said for the one after them.
    fn list(
        most: usize,
        time: Duration,
        mut last: impl FnMut() -> Result<Step, PstError>,
    ) -> Result<(usize, Option<u32>), PstError> {
        let answer = collect(None, most, time, |after| {
            let id = after.map_or(1, |after| after.number() + 1);
            if id > 10 {
                return last();
            }
            Ok(Step::Message(my_mail_pst::Entry {
                id: MessageId::from_number(id),
                subject: None,
                date: None,
                size: None,
                kind: ItemKind::Mail,
            }))
        })?;
        let Answer::Entries { entries, next } = answer else {
            return Err(PstError::Unknown);
        };
        Ok((entries.len(), next.map(MessageId::number)))
    }

    #[test]
    fn a_list_ends_when_it_is_full_or_took_long() {
        let end = || Ok(Step::End);
        assert_eq!(list(100, LIST_TIME, end).ok(), Some((10, None)));
        assert_eq!(list(4, LIST_TIME, end).ok(), Some((4, Some(4))));
        // At least one comes, however slow it is.
        assert_eq!(list(100, Duration::ZERO, end).ok(), Some((1, Some(1))));
        let pause = || Ok(Step::Pause(MessageId::from_number(50)));
        assert_eq!(list(100, LIST_TIME, pause).ok(), Some((10, Some(50))));
        // What was found before an error is told first.
        let error = || Err(PstError::TooMuchWork);
        assert_eq!(list(100, LIST_TIME, error).ok(), Some((10, Some(10))));
    }
}
