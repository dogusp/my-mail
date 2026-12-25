//! Messages on their way from the files to the server: each is read into a file of its own first, as a server wants to know its size, and
//! nothing is kept in memory. A task of its own reads ahead a little.
//!
//! The files lie in `imports` beside the database, for the user alone. A message leaves with its [`Prepared`]; what a my-mail that was
//! killed left is swept away at the next start.

use std::fs::{File, OpenOptions};
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use my_mail_import::{Key, Loss, Message, ReadError};
use my_mail_model::{InternetId, Timestamp};
use my_mail_store::{ImportId, ImportItem, ImportPut, LossToAdd, Store};
use my_mail_system::private::{self, Readers};
use sha2::{Digest as _, Sha256};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio::task::AbortHandle;

use super::look::{self, Opened};
use super::losses::{self, ImportLossKind};
use super::step::Problem;
use super::wait::ImportReason;
use crate::storage::{FreeSpace, NEARLY_FULL};

/// So many MiB of messages wait at most to be sent, or are. One that is larger waits alone.
const ROOM: u32 = 512;

const MIB: u64 = 1024 * 1024;

/// So many rows are read from the store at once.
const ROWS: u32 = 500;

/// Where the messages lie, beside the database `store` is in.
pub(super) fn directory(store: &Store) -> PathBuf {
    crate::storage::directory(store).join("imports")
}

/// Removes what an earlier my-mail left there.
pub(super) fn sweep(directory: &Path) -> io::Result<()> {
    match std::fs::remove_dir_all(directory) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// A file that goes with whoever has it.
#[derive(Debug)]
pub(super) struct Temporary(PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        let path = std::mem::take(&mut self.0);
        let remove = move || {
            if let Err(error) = std::fs::remove_file(path) {
                tracing::debug!(%error, "a prepared message could not be removed; the next start does it");
            }
        };
        // A large file takes a moment.
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => drop(runtime.spawn_blocking(remove)),
            Err(_) => remove(),
        }
    }
}

/// A message that can be sent.
#[derive(Debug)]
pub(super) struct Prepared {
    pub(super) item: ImportItem,
    pub(super) put: ImportPut,
    /// What the file no longer had of it.
    pub(super) lost: Vec<LossToAdd>,
    /// The folders it was in at Gmail beside its own, as they are written there.
    pub(super) also_in: Vec<String>,
    /// It is in its folder already, by another import.
    pub(super) is_there: bool,
    pub(super) file: File,
    /// Where it is: it goes with this.
    pub(super) path: Temporary,
    /// Its place among those that wait, and its bytes.
    pub(super) room: [OwnedSemaphorePermit; 2],
}

/// What the reader has next.
#[derive(Debug)]
pub(super) enum Next {
    /// A message.
    Ready(Box<Prepared>),
    /// A message that cannot be had.
    Lost(ImportItem, Problem),
    /// It goes no further, for this reason.
    Stuck(ImportReason),
    /// The store did not answer.
    Store(my_mail_store::StoreError),
}

/// What is read, and how.
pub(super) struct Reading<O> {
    pub(super) store: Store,
    pub(super) import: ImportId,
    pub(super) source: Arc<tokio::sync::Mutex<O>>,
    pub(super) directory: PathBuf,
    pub(super) free_space: FreeSpace,
    /// The largest message the server takes.
    pub(super) largest: u64,
    /// Whether a message without a `Date` line needs one.
    pub(super) writes_dates: bool,
    /// So many messages at most wait to be sent, or are.
    pub(super) ahead: usize,
}

/// Reads all messages that wait, once, in the order of the files. Dropping it stops it.
pub(super) struct Reader {
    messages: mpsc::Receiver<Next>,
    task: AbortHandle,
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Reader {
    pub(super) fn start<O: Opened>(reading: Reading<O>) -> Self {
        let (tell, messages) = mpsc::channel(reading.ahead.max(1));
        let task = tokio::spawn(async move { read_all(&reading, &tell).await });
        Self {
            messages,
            task: task.abort_handle(),
        }
    }

    /// The next one, if it is there already.
    pub(super) fn ready(&mut self) -> Option<Next> {
        self.messages.try_recv().ok()
    }

    /// The next one; `None` when there are no more.
    pub(super) async fn next(&mut self) -> Option<Next> {
        self.messages.recv().await
    }
}

/// The room a message takes, as permits.
fn room(bytes: u64) -> u32 {
    u32::try_from(bytes.div_ceil(MIB)).map_or(ROOM, |room| room.clamp(1, ROOM))
}

async fn read_all<O: Opened>(reading: &Reading<O>, tell: &mpsc::Sender<Next>) {
    let (files, bytes) = (Semaphore::new(reading.ahead), Semaphore::new(ROOM as usize));
    let (files, bytes) = (Arc::new(files), Arc::new(bytes));
    let mut after = 0;
    loop {
        let items = reading
            .store
            .waiting_import_items(reading.import, after, ROWS);
        let items = match items.await {
            Ok(items) => items,
            Err(error) => {
                let _ = tell.send(Next::Store(error)).await;
                return;
            }
        };
        let Some(last) = items.last() else {
            return;
        };
        after = last.id;
        for item in items {
            // Never closed.
            let (Ok(place), Ok(mut bytes_of)) = (
                Arc::clone(&files).acquire_owned().await,
                Arc::clone(&bytes)
                    .acquire_many_owned(room(item.place.size))
                    .await,
            ) else {
                return;
            };
            let next = read_one(reading, item).await;
            let next = match next {
                Ok(read) => {
                    // The look only knew about how large it is. Those before it leave, so there will be room.
                    let more = room(read.put.size).saturating_sub(room(item.place.size));
                    if more > 0
                        && let Ok(more) = Arc::clone(&bytes).acquire_many_owned(more).await
                    {
                        bytes_of.merge(more);
                    }
                    Next::Ready(Box::new(Prepared {
                        item,
                        put: read.put,
                        lost: read.lost,
                        also_in: read.also_in,
                        is_there: false,
                        file: read.file,
                        path: read.path,
                        room: [place, bytes_of],
                    }))
                }
                Err(next) => next,
            };
            let is_over = matches!(next, Next::Stuck(_) | Next::Store(_));
            if tell.send(next).await.is_err() || is_over {
                return;
            }
        }
    }
}

/// A message in its file.
struct Written {
    put: ImportPut,
    lost: Vec<LossToAdd>,
    also_in: Vec<String>,
    file: File,
    path: Temporary,
}

fn blocked(error: &io::Error) -> Next {
    tracing::warn!(error = %error.kind(), "a message could not be prepared on this computer");
    Next::Stuck(ImportReason::Disk)
}

async fn read_one<O: Opened>(reading: &Reading<O>, item: ImportItem) -> Result<Written, Next> {
    if item.place.size > reading.largest {
        return Err(Next::Lost(item, Problem::TooLarge));
    }
    let free = (reading.free_space)(&reading.directory);
    // Written twice when it lacks its number.
    let needed = NEARLY_FULL.saturating_add(item.place.size.saturating_mul(2));
    if free.is_some_and(|free| free < needed) {
        return Err(Next::Stuck(ImportReason::Disk));
    }
    let new = |directory: PathBuf| async move {
        let made = tokio::task::spawn_blocking(move || new_file(&directory)).await;
        made.unwrap_or_else(|error| Err(io::Error::other(error)))
            .map_err(|error| blocked(&error))
    };
    let (file, path) = new(reading.directory.clone()).await?;
    let key = Key {
        file: item.place.file,
        at: item.place.at,
    };
    let given = reading.source.lock().await.read(key, &file).await;
    let (message, missing) = match given {
        Ok(given) => given.take(),
        Err(ReadError::Output(error)) => return Err(blocked(&error)),
        Err(ReadError::Source(error)) => return Err(Next::Stuck(look::reason(&error))),
        Err(ReadError::Stopped) => return Err(Next::Lost(item, Problem::Stopped)),
        Err(ReadError::NotMail) => return Err(Next::Lost(item, Problem::NotMail)),
        Err(ReadError::TooLarge) => return Err(Next::Lost(item, Problem::TooLarge)),
        Err(ReadError::TotalReached) => return Err(Next::Lost(item, Problem::TooMuch)),
        // It is damaged, or something a newer reader says.
        Err(_) => return Err(Next::Lost(item, Problem::Damaged)),
    };
    let (directory, writes_dates) = (reading.directory.clone(), reading.writes_dates);
    let finished = tokio::task::spawn_blocking(move || {
        finish(&directory, (file, path), message, writes_dates)
    });
    let finished = finished
        .await
        .unwrap_or_else(|error| Err(io::Error::other(error)));
    let (file, path, message, put) = finished.map_err(|error| blocked(&error))?;
    if put.size > reading.largest {
        return Err(Next::Lost(item, Problem::TooLarge));
    }
    let date = put.date;
    let lost = missing.into_iter().map(|Loss { what, name }| {
        let kind: ImportLossKind = what.into();
        losses::of_message(item.id, item.place.folder, date, kind, name)
    });
    Ok(Written {
        lost: lost.collect(),
        also_in: message.also_in,
        put,
        file,
        path,
    })
}

/// A new file for a message.
fn new_file(directory: &Path) -> io::Result<(File, Temporary)> {
    static LAST: AtomicU64 = AtomicU64::new(0);
    private::create_folder(directory)?;
    let number = LAST.fetch_add(1, Ordering::Relaxed);
    let path = directory.join(format!("{}-{number}.eml", std::process::id()));
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(true);
    let file = private::open(&path, &mut options, Readers::User)?;
    Ok((file, Temporary(path)))
}

/// Reads a file from its start and says what its bytes hash to, and how many there are.
fn digest(mut file: &File) -> io::Result<([u8; 32], u64)> {
    file.rewind()?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 128 * 1024];
    let mut size = 0;
    loop {
        let count = match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        hash.update(buffer.get(..count).unwrap_or_default());
        size += count as u64;
    }
    file.rewind()?;
    Ok((hash.finalize().into(), size))
}

/// Writes in front of a message what it lacks and cannot do without: its number, by which it is found again after an answer that never
/// came, and its date where the server goes by that line alone.
fn finish(
    directory: &Path,
    (file, path): (File, Temporary),
    message: Message,
    writes_dates: bool,
) -> io::Result<(File, Temporary, Message, ImportPut)> {
    let (sha256, size) = digest(&file)?;
    let number = message.number.as_ref();
    let number = number.and_then(|number| InternetId::new(number.as_str()));
    let mut top = String::new();
    let message_id = if let Some(number) = number {
        number
    } else {
        // The same bytes get the same number, today and after a restart.
        let made = hex(&sha256) + "@import.invalid";
        top = format!("Message-ID: <{made}>\r\n");
        InternetId::new(&made).ok_or(io::ErrorKind::InvalidData)?
    };
    if writes_dates && !message.has_date_line {
        top.extend(date_line(message.date));
    }
    let put = |sha256, size| ImportPut {
        message_id,
        sha256,
        date: Some(message.date),
        size,
        is_flagged: message.state.is_flagged,
        is_answered: message.state.is_answered,
        labels: Vec::new(),
    };
    if top.is_empty() {
        let put = put(sha256, size);
        return Ok((file, path, message, put));
    }
    let (mut whole, whole_path) = new_file(directory)?;
    whole.write_all(top.as_bytes())?;
    io::copy(&mut &file, &mut whole)?;
    drop((file, path));
    let (sha256, size) = digest(&whole)?;
    whole.seek(SeekFrom::Start(0))?;
    let put = put(sha256, size);
    Ok((whole, whole_path, message, put))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut text, byte| {
        // Writing to a text cannot fail.
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// `Date: Mon, 03 Mar 2014 10:12:00 +0000`; nothing for a time no header can say.
fn date_line(date: Timestamp) -> Option<String> {
    let at = jiff::Timestamp::from_millisecond(date.unix_millis()).ok()?;
    let at = jiff::tz::TimeZone::UTC.to_datetime(at);
    (1900..=9999)
        .contains(&at.year())
        .then(|| format!("Date: {}\r\n", at.strftime("%a, %d %b %Y %H:%M:%S +0000")))
}

#[cfg(test)]
mod tests {
    use my_mail_import::State;

    use super::*;

    const TEXT: &str = "Subject: a\r\n\r\ntext\r\n";

    fn finished(
        directory: &Path,
        number: Option<&str>,
        has_date_line: bool,
        writes_dates: bool,
    ) -> (String, ImportPut) {
        let message = Message {
            // Mon, 3 Mar 2014 10:12:00
            date: Timestamp::from_unix_millis(1_393_841_520_000),
            number: number.map(|number| format!("<{number}>").parse().unwrap()),
            size: 0,
            state: State {
                is_read: false,
                is_flagged: true,
                is_answered: false,
                is_draft: false,
            },
            also_in: Vec::new(),
            has_date_line,
        };
        let (mut file, path) = new_file(directory).unwrap();
        file.write_all(TEXT.as_bytes()).unwrap();
        let (mut file, _path, _, put) =
            finish(directory, (file, path), message, writes_dates).unwrap();
        let mut text = String::new();
        // It stands at its start.
        file.read_to_string(&mut text).unwrap();
        assert_eq!(put.size, text.len() as u64);
        assert_eq!(put.sha256, <[u8; 32]>::from(Sha256::digest(&text)));
        assert!(put.is_flagged);
        (text, put)
    }

    #[test]
    fn a_message_is_only_given_what_it_lacks() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("imports");
        let number = Some("a@example.com");
        for (has_date_line, writes_dates) in [(true, true), (true, false), (false, false)] {
            let (text, put) = finished(&directory, number, has_date_line, writes_dates);
            assert_eq!(text, TEXT);
            assert_eq!(put.message_id.as_str(), "a@example.com");
        }
        let (text, _) = finished(&directory, number, false, true);
        let date = "Date: Mon, 03 Mar 2014 10:12:00 +0000\r\n";
        assert_eq!(text, format!("{date}{TEXT}"));
        let (text, put) = finished(&directory, None, false, true);
        let made = put.message_id.as_str();
        assert_eq!(text, format!("Message-ID: <{made}>\r\n{date}{TEXT}"));
        // The same bytes get the same number, or an import that goes on would not find its own.
        assert!(made.ends_with("@import.invalid"));
        assert_eq!(
            finished(&directory, None, true, false).1.message_id,
            put.message_id
        );
        // Nothing is left behind, outside of a runtime too.
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 0);
    }

    #[test]
    fn what_an_earlier_run_left_goes() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("imports");
        sweep(&directory).unwrap();
        let (_file, path) = new_file(&directory).unwrap();
        std::mem::forget(path);
        sweep(&directory).unwrap();
        assert!(!directory.exists());
        std::fs::write(&directory, "a file").unwrap();
        assert!(sweep(&directory).is_err());
    }

    #[test]
    fn a_date_no_header_can_say_is_left_out() {
        assert_eq!(date_line(Timestamp::from_unix_millis(i64::MAX)), None);
        assert_eq!(
            date_line(Timestamp::from_unix_millis(-9_000_000_000_000)),
            None
        );
    }

    #[test]
    fn a_large_message_waits_alone() {
        let sizes = [0, 1, MIB, MIB + 1, 600 * MIB, u64::MAX];
        assert_eq!(sizes.map(room), [1, 1, 1, 2, ROOM, ROOM]);
    }
}
