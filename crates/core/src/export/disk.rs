//! The files an export writes. Nothing here waits for a server or knows the store; everything can take long, and is called away from the
//! runtime's threads.
//!
//! - All of an export goes into a new folder of its own, which only the user can enter. What is there is never written over.
//! - A file has its name only when it is whole and on the disk. Until then it ends with `.part`, or is called `.my-mail-….part`.
//! - After a restart, or a disk that was taken away, a mailbox file is cut back to where it was safe.

use std::fs::{self, File, OpenOptions};
use std::future::Future;
use std::io::{self, BufReader, BufWriter, ErrorKind, Read, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use my_mail_mime::{MboxError, MboxWriter};
use my_mail_model::Timestamp;
use my_mail_system::private::{self, Readers};
use my_mail_system::replace;
use tokio::io::AsyncWriteExt as _;
use tokio::runtime::Handle;
use tokio::sync::watch;

use super::names::{self, EML, MBOX, PART};

/// So many names are tried.
const NAMES: u32 = 10_000;

/// What stick with an old file system takes for one file.
const OLD_LIMIT: u64 = u32::MAX as u64;

tokio::task_local! {
    /// Held by all work on the files of a run, also by what nobody waits for any more.
    static WORK: watch::Receiver<()>;
}

/// Runs `run`, and ends only when all its work on files has ended: what is given up in the middle (a message on its way, a run that is told
/// to leave off) can't be stopped there, and the next run uses the same files.
pub(super) async fn to_the_end<T>(run: impl Future<Output = T>) -> T {
    let (all, work) = watch::channel(());
    let done = WORK.scope(work, run).await;
    all.closed().await;
    done
}

/// `task` belongs to the run it is made in, though it is spawned.
pub(super) fn of_this_run<T>(task: impl Future<Output = T>) -> impl Future<Output = T> {
    let work = WORK.try_get().ok();
    async move {
        match work {
            Some(work) => WORK.scope(work, task).await,
            None => task.await,
        }
    }
}

/// A new file that is written to bit by bit. Dropped in the middle, it still belongs to the run until the last bit is written and it is closed.
pub(super) struct Writing(Option<tokio::fs::File>);

impl Writing {
    pub(super) fn new(file: File) -> Self {
        Self(Some(tokio::fs::File::from_std(file)))
    }

    /// `None` never comes: it is only taken out at the end.
    pub(super) fn file(&mut self) -> io::Result<&mut tokio::fs::File> {
        self.0.as_mut().ok_or_else(|| ErrorKind::NotFound.into())
    }

    /// All of it is written, not yet safe on the disk.
    pub(super) async fn whole(mut self) -> io::Result<File> {
        self.file()?.flush().await?;
        match self.0.take() {
            Some(file) => Ok(file.into_std().await),
            None => Err(ErrorKind::NotFound.into()),
        }
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        if let (Some(mut file), Ok(runtime)) = (self.0.take(), Handle::try_current()) {
            runtime.spawn(of_this_run(async move {
                // It is thrown away; only that it ends matters.
                let _ = file.flush().await;
                drop(file.into_std().await);
            }));
        }
    }
}

/// Runs file work away from the runtime's threads.
pub(super) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    let of_run = WORK.try_get().ok();
    #[cfg(test)]
    let under_way = under_way::begin();
    let done = tokio::task::spawn_blocking(move || {
        let done = work();
        // Both are held until here: that is what says that it is under way.
        drop(of_run);
        #[cfg(test)]
        drop(under_way);
        done
    });
    let done = done.await;
    done.unwrap_or_else(|_| Err(io::Error::other("the work on the file was stopped")))
}

/// Work on files that nobody waits for any more goes on by itself. A program that ends takes it along; a test that ends only a part of
/// one waits for it, or the old and the new one would write at the same time.
#[cfg(test)]
pub(super) mod under_way {
    use std::cell::RefCell;
    use std::sync::Arc;
    use std::time::Duration;

    thread_local! {
        /// Each test has a thread of its own, and all it begins starts from there.
        static WORK: RefCell<Arc<()>> = RefCell::default();
    }

    /// Kept for as long as the work goes on.
    pub(super) fn begin() -> Arc<()> {
        WORK.with_borrow(Arc::clone)
    }

    /// Until nothing of this test's is under way.
    pub(in crate::export) async fn is_over() {
        while WORK.with_borrow(Arc::strong_count) > 1 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }
}

fn is_there(path: &Path) -> bool {
    // A link that leads nowhere is there too.
    fs::symlink_metadata(path).is_ok()
}

/// Makes the folder for an export in `place`, under this name or the next that is free.
pub(super) fn new_folder(place: &Path, name: &str) -> io::Result<PathBuf> {
    if !place.is_dir() {
        return Err(ErrorKind::NotFound.into());
    }
    for number in 1..=NAMES {
        let folder = place.join(names::numbered(name, number, ""));
        match private::create_new_folder(&folder) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            made => {
                made?;
                private::flush_folder(place)?;
                return Ok(folder);
            }
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

/// Where a message lies until it is in its place.
pub(super) fn message_part(root: &Path, item: i64) -> PathBuf {
    root.join(format!(".my-mail-{item}{PART}"))
}

/// The messages an earlier run left in `root`, by their number in the export.
pub(super) fn left(root: &Path) -> io::Result<Vec<(i64, PathBuf)>> {
    let mut left = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        let item = name.to_str().and_then(|name| {
            let number = name.strip_prefix(".my-mail-")?.strip_suffix(PART)?;
            number.parse().ok()
        });
        if let Some(item) = item {
            left.push((item, entry.path()));
        }
    }
    Ok(left)
}

/// Removes a file, if it is there.
pub(super) fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// A new file at `path`, in place of what an earlier run left there.
pub(super) fn new_part(path: &Path) -> io::Result<File> {
    remove(path)?;
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    private::open(path, &mut options, Readers::AsUsual)
}

fn is_same(one: &Path, other: &Path) -> io::Result<bool> {
    let (one, other) = (File::open(one)?, File::open(other)?);
    if one.metadata()?.len() != other.metadata()?.len() {
        return Ok(false);
    }
    let (mut one, mut other) = (BufReader::new(one).bytes(), BufReader::new(other).bytes());
    loop {
        match (one.next().transpose()?, other.next().transpose()?) {
            (None, None) => return Ok(true),
            (one, other) if one != other => return Ok(false),
            _ => {}
        }
    }
}

/// The files with the names of `stem` and `ending` in `folder` that are there.
pub(super) fn named<'a>(
    folder: &'a Path,
    stem: &'a str,
    ending: &'a str,
) -> impl Iterator<Item = PathBuf> + 'a {
    let all = (1..=NAMES).map(move |number| folder.join(names::numbered(stem, number, ending)));
    all.take_while(|path| is_there(path))
}

/// Whether a file with one of the names of `stem` and `ending` in `folder` is `part` in every byte: my-mail was ended after it had put it there
/// and before that was written down.
pub(super) fn is_put(part: &Path, folder: &Path, stem: &str, ending: &str) -> io::Result<bool> {
    for there in named(folder, stem, ending) {
        if there.is_file() && is_same(part, &there)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Gives the whole file `part` the first free name of `stem` and `ending` in `folder`, and says which.
///
/// `part` stays where the disk can give a file two names: whoever knows that the message is written removes it. In either case nothing
/// has the name at any moment but the whole file.
pub(super) fn put(part: &Path, folder: &Path, stem: &str, ending: &str) -> io::Result<PathBuf> {
    let second_name = |part: &Path, to: &Path| fs::hard_link(part, to);
    put_by(second_name, part, folder, stem, ending)
}

/// The names a message can get, in this order. Some disks take shorter ones only: one that is encrypted, for example. And somebody can
/// send as many alike as he likes: then its own number is in the name.
fn stems(stem: &str, id: i64) -> [String; 3] {
    let short = names::shorter(stem);
    [stem.to_owned(), short.to_owned(), format!("{short} ({id})")]
}

/// [`put`] for a message with this number.
pub(super) fn put_message(part: &Path, folder: &Path, stem: &str, id: i64) -> io::Result<PathBuf> {
    let [long, short, numbered] = stems(stem, id);
    match put(part, folder, &long, EML) {
        Err(error) if error.kind() == ErrorKind::InvalidFilename => {
            match put(part, folder, &short, EML) {
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                    put(part, folder, &numbered, EML)
                }
                put => put,
            }
        }
        Err(error) if error.kind() == ErrorKind::AlreadyExists => put(part, folder, &numbered, EML),
        put => put,
    }
}

/// [`is_put`] for a message with this number.
pub(super) fn is_message_put(part: &Path, folder: &Path, stem: &str, id: i64) -> io::Result<bool> {
    for stem in stems(stem, id) {
        if is_put(part, folder, &stem, EML)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn put_by(
    second_name: impl Fn(&Path, &Path) -> io::Result<()>,
    part: &Path,
    folder: &Path,
    stem: &str,
    ending: &str,
) -> io::Result<PathBuf> {
    for number in 1..=NAMES {
        let to = folder.join(names::numbered(stem, number, ending));
        if is_there(&to) {
            continue;
        }
        // A memory stick, or a folder that was let into a sandbox, gives a file one name only.
        let named = match second_name(part, &to) {
            Err(error) if error.kind() != ErrorKind::AlreadyExists => {
                replace::rename_new(part, &to)
            }
            named => named,
        };
        match named {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            named => named?,
        }
        private::mark_from_the_internet(&to);
        private::flush_folder(folder)?;
        return Ok(to);
    }
    Err(ErrorKind::AlreadyExists.into())
}

/// The file has the time of the message, so that a file manager sorts them. A disk that refuses it is no reason not to save.
pub(super) fn date(file: &File, date: Timestamp) {
    let since = u64::try_from(date.unix_millis()).ok();
    let time =
        since.and_then(|since| SystemTime::UNIX_EPOCH.checked_add(Duration::from_millis(since)));
    if let Some(time) = time
        && let Err(error) = file.set_modified(time)
    {
        tracing::debug!(kind = ?error.kind(), "a saved message could not be given its time");
    }
}

/// Makes `folder` below `root`, with those above it.
pub(super) fn make_folder(root: &Path, folder: &Path) -> io::Result<()> {
    if !root.is_dir() {
        // The disk was taken away: nothing is made where it was.
        return Err(ErrorKind::NotFound.into());
    }
    private::create_folder(&root.join(folder))
}

/// Why nothing more goes into a mailbox file.
#[derive(Debug)]
pub(super) enum Refused {
    /// The disk takes no larger file. The next message needs a new one.
    TooLarge,
    /// The message that was fetched could not be read again, or the file could not be written.
    Io(io::Error),
}

impl From<io::Error> for Refused {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// How a mailbox file was found.
#[derive(Debug)]
pub(super) enum Reopened {
    /// It goes on here.
    Open(Mailbox),
    /// It is whole and has its name.
    Whole,
    /// It is not there, or not what it was: what was in it has to be saved again.
    Lost,
}

/// A mailbox file that is being written.
#[derive(Debug)]
pub(super) struct Mailbox {
    file: File,
    part: PathBuf,
    /// Up to here there are whole messages.
    at: u64,
}

impl Mailbox {
    /// The first free name of `place` for a new mailbox file below `root`, where `taken` has the names of those that are not made yet.
    pub(super) fn free_name(root: &Path, place: &Path, taken: &[String]) -> io::Result<String> {
        let stem = place.to_string_lossy();
        for number in 1..=NAMES {
            let name = names::numbered(&stem, number, MBOX);
            let is_taken = taken.iter().any(|own| names::key(own) == names::key(&name));
            if !is_taken
                && !is_there(&root.join(&name))
                && !is_there(&root.join(format!("{name}{PART}")))
            {
                return Ok(name);
            }
        }
        Err(ErrorKind::AlreadyExists.into())
    }

    /// Goes on with the file `name` below `root`, which is safe up to `safe_bytes`.
    pub(super) fn reopen(root: &Path, name: &str, safe_bytes: u64) -> io::Result<Reopened> {
        if !root.is_dir() {
            return Err(ErrorKind::NotFound.into());
        }
        let (whole, part) = (root.join(name), root.join(format!("{name}{PART}")));
        if safe_bytes == 0 {
            if let Some(folder) = part.parent() {
                private::create_folder(folder)?;
            }
            let file = new_part(&part)?;
            return Ok(Reopened::Open(Self { file, part, at: 0 }));
        }
        let mut options = OpenOptions::new();
        let mut file = match options.read(true).write(true).open(&part) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                let is_whole = whole
                    .metadata()
                    .is_ok_and(|own| own.is_file() && own.len() == safe_bytes);
                return Ok(if is_whole {
                    Reopened::Whole
                } else {
                    Reopened::Lost
                });
            }
            Err(error) => return Err(error),
        };
        if file.metadata()?.len() < safe_bytes {
            return Ok(Reopened::Lost);
        }
        file.set_len(safe_bytes)?;
        file.seek(SeekFrom::Start(safe_bytes))?;
        Ok(Reopened::Open(Self {
            file,
            part,
            at: safe_bytes,
        }))
    }

    /// So many bytes are in it.
    pub(super) const fn len(&self) -> u64 {
        self.at
    }

    /// Adds the message in the file `message`. When that fails there is nothing of it in here.
    pub(super) fn add(
        &mut self,
        sender: Option<&str>,
        date: Timestamp,
        message: &Path,
        free: impl FnOnce() -> Option<u64>,
    ) -> Result<(), Refused> {
        let source = File::open(message)?;
        let size = source.metadata()?.len();
        let written = self.write(sender, date, source);
        let error = match written {
            Ok(at) => {
                self.at = at;
                return Ok(());
            }
            Err(error) => error,
        };
        self.file.set_len(self.at)?;
        self.file.seek(SeekFrom::Start(self.at))?;
        // An old file system says "full" of a file that is as large as it takes.
        let is_at_the_limit = self.at <= OLD_LIMIT && self.at.saturating_add(size) >= OLD_LIMIT;
        let has_room = || free().is_some_and(|free| free > size.saturating_mul(2));
        let is_too_large = error.kind() == ErrorKind::FileTooLarge
            || (error.kind() == ErrorKind::StorageFull && is_at_the_limit && has_room());
        Err(if is_too_large {
            Refused::TooLarge
        } else {
            Refused::Io(error)
        })
    }

    fn write(&mut self, sender: Option<&str>, date: Timestamp, source: File) -> io::Result<u64> {
        let of = |error| match error {
            MboxError::Read(error) | MboxError::Write(error) => error,
            error => io::Error::other(error),
        };
        let mut writer = MboxWriter::new(BufWriter::new(&mut self.file));
        writer
            .write_message(sender, date, &mut BufReader::new(source))
            .map_err(of)?;
        writer.finish().map_err(of)?.flush()?;
        self.file.stream_position()
    }

    /// Everything that is in it is on the disk when this returns.
    pub(super) fn flush(&mut self) -> io::Result<u64> {
        self.file.sync_all()?;
        if let Some(folder) = self.part.parent() {
            private::flush_folder(folder)?;
        }
        Ok(self.at)
    }

    /// Nothing more comes into it: it gets its name, or the next that is free. Only after [`Self::flush`].
    pub(super) fn finish(self) -> io::Result<()> {
        let Self { file, part, at } = self;
        drop(file);
        if at == 0 {
            return remove(&part);
        }
        let name = part.to_string_lossy();
        let stem = name
            .strip_suffix(PART)
            .and_then(|name| name.strip_suffix(MBOX));
        let folder = part.parent();
        let stem = stem.and_then(|stem| Path::new(stem).file_name()?.to_str());
        let (Some(folder), Some(stem)) = (folder, stem) else {
            return Err(ErrorKind::InvalidFilename.into());
        };
        if !is_put(&part, folder, stem, MBOX)? {
            put(&part, folder, stem, MBOX)?;
        }
        remove(&part)
    }
}

#[cfg(test)]
mod tests {
    use my_mail_mime::MboxReader;

    use super::*;

    const DATE: Timestamp = Timestamp::from_unix_millis(1_393_841_520_000);

    /// What a run gave up in the middle would otherwise meet the next one in the same files.
    #[tokio::test]
    async fn a_run_ends_only_when_its_work_on_files_has() {
        let (begun, has_begun) = tokio::sync::oneshot::channel();
        let (go, may_go) = std::sync::mpsc::channel::<()>();
        let is_done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let done = is_done.clone();
        let run = to_the_end(async {
            let task = tokio::spawn(of_this_run(async move {
                blocking(move || {
                    begun.send(()).unwrap();
                    may_go.recv().unwrap();
                    done.store(true, std::sync::atomic::Ordering::SeqCst);
                    Ok(())
                })
                .await
            }));
            has_begun.await.unwrap();
            task.abort();
            assert!(task.await.unwrap_err().is_cancelled());
            "left"
        });
        let mut run = std::pin::pin!(run);
        let early = tokio::time::timeout(Duration::from_millis(50), &mut run);
        assert!(early.await.is_err(), "the file is still written to");
        go.send(()).unwrap();
        assert_eq!(run.await, "left");
        assert!(is_done.load(std::sync::atomic::Ordering::SeqCst));
    }

    /// Nothing waits outside a run, and a file that is given up in the middle is closed before the run ends.
    #[tokio::test]
    async fn a_file_given_up_in_the_middle_is_closed_before_the_run_ends() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("one.part");
        let own = path.clone();
        to_the_end(async move {
            let file = blocking(move || new_part(&own)).await.unwrap();
            let mut file = Writing::new(file);
            let words = vec![b'a'; 1 << 20];
            file.file().unwrap().write_all(&words).await.unwrap();
        })
        .await;
        assert_eq!(fs::metadata(&path).unwrap().len(), 1 << 20);
        let file = Writing::new(new_part(&path).unwrap());
        assert_eq!(file.whole().await.unwrap().metadata().unwrap().len(), 0);
    }

    fn source(folder: &Path, text: &str) -> PathBuf {
        let path = folder.join("source");
        fs::write(&path, text).unwrap();
        path
    }

    fn open(root: &Path, name: &str, safe: u64) -> Mailbox {
        match Mailbox::reopen(root, name, safe).unwrap() {
            Reopened::Open(mailbox) => mailbox,
            other => panic!("{other:?}"),
        }
    }

    fn read(path: &Path) -> Vec<String> {
        let mut reader = MboxReader::new(BufReader::new(File::open(path).unwrap())).unwrap();
        let mut all = Vec::new();
        loop {
            let mut message = Vec::new();
            if reader.read_message(&mut message).unwrap().is_none() {
                return all;
            }
            all.push(String::from_utf8(message).unwrap());
        }
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn every_export_has_a_folder_of_its_own() {
        let place = tempfile::tempdir().unwrap();
        let first = new_folder(place.path(), "Work").unwrap();
        fs::write(first.join("mine"), "kept").unwrap();
        let second = new_folder(place.path(), "Work").unwrap();
        assert!(second.ends_with("Work 2") && names(&second).is_empty());
        assert_eq!(fs::read(first.join("mine")).unwrap(), b"kept");
        let nowhere = new_folder(&place.path().join("gone"), "Work").unwrap_err();
        assert_eq!(nowhere.kind(), ErrorKind::NotFound);
        assert!(!place.path().join("gone").exists());
        assert!(make_folder(&place.path().join("gone"), Path::new("Inbox")).is_err());
    }

    #[test]
    fn a_file_never_takes_the_place_of_another() {
        let place = tempfile::tempdir().unwrap();
        let root = place.path();
        fs::write(root.join("Offer.eml"), "of the user").unwrap();
        fs::create_dir(root.join("Offer 2.eml")).unwrap();
        let part = message_part(root, 7);
        new_part(&part).unwrap().write_all(b"message").unwrap();
        assert_eq!(left(root).unwrap(), [(7, part.clone())]);
        assert!(
            put(&part, root, "Offer", ".eml")
                .unwrap()
                .ends_with("Offer 3.eml")
        );
        assert_eq!(fs::read(root.join("Offer.eml")).unwrap(), b"of the user");
        // my-mail was ended before it wrote that down.
        new_part(&part).unwrap().write_all(b"message").unwrap();
        assert!(is_put(&part, root, "Offer", ".eml").unwrap());
        new_part(&part).unwrap().write_all(b"another").unwrap();
        assert!(!is_put(&part, root, "Offer", ".eml").unwrap());
        assert!(!is_put(&part, root, "None", ".eml").unwrap());
        remove(&part).unwrap();
        remove(&part).unwrap();
        assert_eq!(names(root), ["Offer 2.eml", "Offer 3.eml", "Offer.eml"]);
        assert_eq!(left(root).unwrap(), []);
    }

    #[test]
    fn where_all_names_are_taken_a_message_gets_its_number() {
        let place = tempfile::tempdir().unwrap();
        let root = place.path();
        for number in 1..=NAMES {
            File::create(root.join(names::numbered("Offer", number, EML))).unwrap();
        }
        let part = message_part(root, 7);
        new_part(&part).unwrap().write_all(b"message").unwrap();
        assert!(!is_message_put(&part, root, "Offer", 7).unwrap());
        let put = put_message(&part, root, "Offer", 7).unwrap();
        assert!(put.ends_with("Offer (7).eml"));
        new_part(&part).unwrap().write_all(b"message").unwrap();
        assert!(is_message_put(&part, root, "Offer", 7).unwrap());
    }

    #[test]
    fn where_a_file_has_one_name_only_it_is_whole_as_well() {
        let place = tempfile::tempdir().unwrap();
        let root = place.path();
        fs::write(root.join("Offer.eml"), "of the user").unwrap();
        let part = message_part(root, 7);
        new_part(&part).unwrap().write_all(b"message").unwrap();
        // my-mail can end, or the stick be pulled out, wherever this fails: then nothing has a name that a file is to get.
        let gone = |_: &Path, _: &Path| {
            assert_eq!(names(root), [".my-mail-7.part", "Offer.eml"]);
            fs::rename(&part, root.join("aside")).unwrap();
            Err(ErrorKind::Unsupported.into())
        };
        let failed = put_by(gone, &part, root, "Offer", ".eml").unwrap_err();
        assert_eq!(failed.kind(), ErrorKind::NotFound);
        assert_eq!(names(root), ["Offer.eml", "aside"], "no empty file");
        fs::rename(root.join("aside"), &part).unwrap();

        let no_second = |_: &Path, _: &Path| Err(ErrorKind::Unsupported.into());
        let put = put_by(no_second, &part, root, "Offer", ".eml").unwrap();
        assert!(put.ends_with("Offer 2.eml"));
        assert_eq!(fs::read(put).unwrap(), b"message");
        assert_eq!(names(root), ["Offer 2.eml", "Offer.eml"]);
        assert_eq!(fs::read(root.join("Offer.eml")).unwrap(), b"of the user");
    }

    #[test]
    fn a_mailbox_file_has_its_name_only_when_it_is_whole() {
        let place = tempfile::tempdir().unwrap();
        let root = place.path().join("Work");
        fs::create_dir(&root).unwrap();
        let mut mailbox = open(&root, "Projects/Hall.mbox", 0);
        let message = source(place.path(), "Subject: 1\r\n\r\nFrom here\r\n");
        mailbox
            .add(Some("mara@example.org"), DATE, &message, || None)
            .unwrap();
        assert_eq!(names(&root.join("Projects")), ["Hall.mbox.part"]);
        let safe = mailbox.flush().unwrap();
        assert_eq!(safe, mailbox.len());
        // Somebody made one of that name meanwhile.
        fs::write(root.join("Projects/Hall.mbox"), "of the user").unwrap();
        mailbox.finish().unwrap();
        assert_eq!(names(&root.join("Projects")), ["Hall 2.mbox", "Hall.mbox"]);
        assert_eq!(
            read(&root.join("Projects/Hall 2.mbox")),
            ["Subject: 1\n\nFrom here\n"]
        );
    }

    #[test]
    fn after_a_crash_it_goes_on_from_where_it_was_safe() {
        let place = tempfile::tempdir().unwrap();
        let root = place.path().join("Work");
        fs::create_dir(&root).unwrap();
        let mut mailbox = open(&root, "Inbox.mbox", 0);
        let add = |mailbox: &mut Mailbox, text: &str| {
            mailbox
                .add(None, DATE, &source(place.path(), text), || None)
                .unwrap();
        };
        add(&mut mailbox, "Subject: 1\n\none\n");
        let safe = mailbox.flush().unwrap();
        add(&mut mailbox, "Subject: 2\n\nhalf");
        drop(mailbox);
        let mut mailbox = open(&root, "Inbox.mbox", safe);
        add(&mut mailbox, "Subject: 2\n\ntwo\n");
        let safe = mailbox.flush().unwrap();
        mailbox.finish().unwrap();
        let whole = root.join("Inbox.mbox");
        assert_eq!(read(&whole), ["Subject: 1\n\none\n", "Subject: 2\n\ntwo\n"]);
        // Ended before the second name was taken away: there is one file, not two.
        fs::hard_link(&whole, root.join("Inbox.mbox.part")).unwrap();
        open(&root, "Inbox.mbox", safe).finish().unwrap();
        assert_eq!(names(&root), ["Inbox.mbox"]);
        // Ended before that was written down.
        let found = Mailbox::reopen(&root, "Inbox.mbox", safe).unwrap();
        assert!(matches!(found, Reopened::Whole));
        // Taken away, or changed.
        let found = Mailbox::reopen(&root, "Inbox.mbox", safe - 1).unwrap();
        assert!(matches!(found, Reopened::Lost));
        fs::write(root.join("Sent.mbox.part"), "short").unwrap();
        let found = Mailbox::reopen(&root, "Sent.mbox", 100).unwrap();
        assert!(matches!(found, Reopened::Lost));
        let gone = Mailbox::reopen(&place.path().join("gone"), "Inbox.mbox", 0).unwrap_err();
        assert_eq!(gone.kind(), ErrorKind::NotFound);
    }

    #[test]
    fn an_empty_one_leaves_nothing() {
        let place = tempfile::tempdir().unwrap();
        open(place.path(), "Inbox.mbox", 0).finish().unwrap();
        assert_eq!(names(place.path()), [""; 0]);
    }

    #[test]
    fn a_name_is_free_when_no_file_has_it_and_none_will() {
        let place = tempfile::tempdir().unwrap();
        fs::write(place.path().join("Inbox.mbox"), "").unwrap();
        fs::write(place.path().join("Inbox 2.mbox.part"), "").unwrap();
        let name =
            |taken: &[String]| Mailbox::free_name(place.path(), Path::new("Inbox"), taken).unwrap();
        assert_eq!(name(&[]), "Inbox 3.mbox");
        assert_eq!(name(&["inbox 3.MBOX".to_owned()]), "Inbox 4.mbox");
    }

    #[test]
    fn a_message_that_does_not_fit_leaves_the_others_whole() {
        let place = tempfile::tempdir().unwrap();
        let mut mailbox = open(place.path(), "Inbox.mbox", 0);
        let message = source(place.path(), "Subject: 1\n\none\n");
        mailbox.add(None, DATE, &message, || None).unwrap();
        let gone = mailbox.add(None, DATE, &place.path().join("none"), || None);
        assert!(matches!(gone, Err(Refused::Io(_))));
        mailbox.flush().unwrap();
        mailbox.finish().unwrap();
        assert_eq!(read(&place.path().join("Inbox.mbox")).len(), 1);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_full_disk_is_no_large_file() {
        let place = tempfile::tempdir().unwrap();
        let message = source(place.path(), "Subject: 1\n\none\n");
        let full = |at| Mailbox {
            file: OpenOptions::new().write(true).open("/dev/full").unwrap(),
            part: place.path().join("x"),
            at,
        };
        // A device cannot be cut back, so that error comes first; the file is thrown away then.
        let refused = full(0).add(None, DATE, &message, || Some(u64::MAX));
        assert!(matches!(refused, Err(Refused::Io(_))));
    }

    #[cfg(unix)]
    #[test]
    fn only_the_user_can_enter() {
        use std::os::unix::fs::MetadataExt as _;

        let place = tempfile::tempdir().unwrap();
        let folder = new_folder(place.path(), "Work").unwrap();
        assert_eq!(fs::metadata(&folder).unwrap().mode() & 0o777, 0o700);
        make_folder(&folder, Path::new("Projects/Hall")).unwrap();
        let inner = fs::metadata(folder.join("Projects/Hall")).unwrap();
        assert_eq!(inner.mode() & 0o777, 0o700);
    }

    #[test]
    fn a_file_has_the_time_of_its_message() {
        let place = tempfile::tempdir().unwrap();
        let file = File::create(place.path().join("a")).unwrap();
        date(&file, DATE);
        let time = file.metadata().unwrap().modified().unwrap();
        let since = time.duration_since(SystemTime::UNIX_EPOCH).unwrap();
        assert_eq!(since.as_millis(), 1_393_841_520_000);
        // Before 1970: it keeps the time it has.
        date(&file, Timestamp::from_unix_millis(-1));
    }
}
