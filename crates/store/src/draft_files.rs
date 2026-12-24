//! The files that go with mail being written: copies of what the user attached.
//!
//! `drafts/<name>` beside the database, the directory `0700` and the files `0600` (ARCHITECTURE
//! §6). They are copies because the original can be moved, changed or deleted before the message
//! is out, and because a file chosen through the portal is only lent. Until the server has the file
//! this may be the only copy, so unlike a body it is **flushed to the disk**, with its directory,
//! before a row names it.
//!
//! A file no row names is left from a crash; [`DraftFiles::sweep`] removes it at the next start.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest as _, Sha256};

use crate::contents::{is_directory, private_directory};
use crate::files::DataDirectory;
use crate::paths::Beside;
use crate::{StoreError, system};

/// How much is copied between two looks at whether to go on.
const CHUNK: usize = 256 * 1024;

/// The files of drafts, below the directory of the database.
#[derive(Debug, Clone)]
pub(crate) struct DraftFiles {
    data: DataDirectory,
    directory: PathBuf,
}

/// A copy that was made and has no row yet. Dropped before [`Copied::keep`], it is removed.
#[derive(Debug)]
pub struct Copied {
    path: PathBuf,
    name: String,
    size: u64,
    sha256: Option<[u8; 32]>,
    kept: bool,
}

impl Copied {
    /// Its size in bytes.
    #[must_use]
    pub const fn size(&self) -> u64 {
        self.size
    }

    /// The sum of its bytes, when they were seen on their way into it or summed since. It is kept with the file, so that other bytes
    /// in its place are noticed.
    #[must_use]
    pub const fn sha256(&self) -> Option<[u8; 32]> {
        self.sha256
    }

    /// Whether it has the bytes that `noted` is the sum of. Without one that cannot be told, and is taken to be so.
    #[must_use]
    pub fn is_what_was_noted(&self, noted: Option<[u8; 32]>) -> bool {
        noted.is_none() || noted == self.sha256
    }

    /// Its name in the folder.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// The name a row calls it by. A row that is written now keeps it.
    pub(crate) fn keep(&mut self) -> &str {
        self.kept = true;
        &self.name
    }

    /// The row could not be written after all.
    pub(crate) fn release(&mut self) {
        self.kept = false;
    }
}

impl Drop for Copied {
    fn drop(&mut self) {
        if !self.kept
            && let Err(error) = fs::remove_file(&self.path)
            && error.kind() != io::ErrorKind::NotFound
        {
            // The next start finds it.
            tracing::warn!(kind = ?error.kind(), "an unused copy of a file could not be removed");
        }
    }
}

/// Why a file could not be copied.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CopyError {
    /// The file the user chose cannot be read.
    #[error("the file could not be read")]
    Read(#[source] io::Error),
    /// The copy cannot be written.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// It is larger than allowed.
    #[error("the file is larger than {limit} bytes")]
    TooLarge {
        /// The largest size.
        limit: u64,
    },
    /// Whoever asked for it no longer wants it.
    #[error("the copying was stopped")]
    Stopped,
}

impl DraftFiles {
    /// The files beside the database in `data`. Nothing is created before the first copy.
    pub(crate) fn new(data: &DataDirectory) -> Self {
        Self {
            directory: data.beside(Beside::DraftFiles),
            data: data.clone(),
        }
    }

    /// An error of the file at `path`, by the name the user knows.
    fn failed(&self, path: &Path, error: io::Error) -> StoreError {
        self.data.name(StoreError::from_io(path, error))
    }

    /// Copies `source`, at most `limit` bytes, and flushes it to the disk. `go_on` is asked between
    /// two pieces.
    pub(crate) fn copy(
        &self,
        source: &mut dyn Read,
        limit: u64,
        go_on: &dyn Fn() -> bool,
    ) -> Result<Copied, CopyError> {
        let (mut copied, mut file) = self.begin()?;
        let failed = |error| CopyError::Store(self.failed(&copied.path, error));
        let mut size = 0_u64;
        let mut sum = Sha256::new();
        let mut piece = vec![0; CHUNK];
        loop {
            if !go_on() {
                return Err(CopyError::Stopped);
            }
            let read = match source.read(&mut piece) {
                Ok(0) => break,
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(CopyError::Read(error)),
            };
            size = size.saturating_add(read as u64);
            if size > limit {
                return Err(CopyError::TooLarge { limit });
            }
            sum.update(&piece[..read]);
            file.write_all(&piece[..read]).map_err(failed)?;
        }
        copied.sha256 = Some(sum.finalize().into());
        Ok(self.seal(copied, &file)?)
    }

    /// An empty file for a copy that comes piece by piece; [`DraftFiles::seal`] ends it.
    pub(crate) fn begin(&self) -> Result<(Copied, File), StoreError> {
        private_directory(&self.directory).map_err(|error| self.data.name(error))?;
        let name = unique();
        let path = self.directory.join(&name);
        let file = system::create_new(&path).map_err(|error| self.failed(&path, error))?;
        let copied = Copied {
            path,
            name,
            size: 0,
            sha256: None,
            kept: false,
        };
        Ok((copied, file))
    }

    /// Flushes a copy that is whole, with its directory, and takes its size.
    pub(crate) fn seal(&self, mut copied: Copied, file: &File) -> Result<Copied, StoreError> {
        let size = file
            .sync_all()
            .and_then(|()| system::flush_directory(&self.directory))
            .and_then(|()| file.metadata())
            .map_err(|error| self.failed(&copied.path, error))?
            .len();
        copied.size = size;
        Ok(copied)
    }

    /// Reads a copy that is whole once more, and takes its sum.
    pub(crate) fn sum(&self, mut copied: Copied) -> Result<Copied, StoreError> {
        let failed = |error| self.failed(&copied.path, error);
        let mut file = self.open(&copied.name)?;
        let mut sum = Sha256::new();
        let mut piece = vec![0; CHUNK];
        loop {
            match file.read(&mut piece) {
                Ok(0) => break,
                Ok(read) => sum.update(&piece[..read]),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(failed(error)),
            }
        }
        copied.sha256 = Some(sum.finalize().into());
        Ok(copied)
    }

    /// Opens the copy named `name`.
    pub(crate) fn open(&self, name: &str) -> Result<File, StoreError> {
        let path = self.path_of(name)?;
        self.is_there()?;
        system::open(&path).map_err(|error| self.failed(&path, error))
    }

    /// Where the copy named `name` is, for whoever reads it in its own time: it is there, and no link.
    pub(crate) fn place_of(&self, name: &str) -> Result<PathBuf, StoreError> {
        self.open(name)?;
        self.path_of(name)
    }

    /// Removes these copies. One that is not there is removed already; one that stays is found by
    /// [`DraftFiles::sweep`].
    pub(crate) fn remove(&self, names: &[String]) {
        for name in names {
            let removed = self
                .is_there()
                .and_then(|_| self.path_of(name))
                .and_then(|path| fs::remove_file(&path).map_err(|error| self.failed(&path, error)));
            if let Err(error) = removed
                && !matches!(&error, StoreError::Io { source, .. }
                    if source.kind() == io::ErrorKind::NotFound)
            {
                tracing::warn!(%error, "a copy of an attached file could not be removed");
            }
        }
    }

    /// Removes every copy that is not among `known`. Only at the start, before new ones are made.
    pub(crate) fn sweep(&self, known: &HashSet<String>) -> Result<(), StoreError> {
        if !self.is_there()? {
            return Ok(());
        }
        let failed = |error| self.failed(&self.directory, error);
        let listing = match fs::read_dir(&self.directory) {
            Ok(listing) => listing,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(failed(error)),
        };
        let mut unknown = Vec::new();
        for entry in listing {
            if let Ok(name) = entry.map_err(failed)?.file_name().into_string()
                && is_name(&name)
                && !known.contains(&name)
            {
                unknown.push(name);
            }
        }
        self.remove(&unknown);
        Ok(())
    }

    /// Whether the directory is there. One that is a link is refused: what lies behind it is not ours to
    /// read or remove.
    fn is_there(&self) -> Result<bool, StoreError> {
        is_directory(&self.directory).map_err(|error| self.data.name(error))
    }

    fn path_of(&self, name: &str) -> Result<PathBuf, StoreError> {
        if is_name(name) {
            Ok(self.directory.join(name))
        } else {
            // Written by hand: it could lead anywhere.
            Err(self.data.name(StoreError::InvalidRow {
                path: self.directory.clone(),
                table: "draft_files",
                column: "stored",
            }))
        }
    }
}

/// Whether `name` is one [`unique`] makes.
pub(crate) fn is_name(name: &str) -> bool {
    name.len() > 5
        && name.starts_with("file-")
        && name[5..]
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'-')
}

/// A name no other copy has, that says nothing of the file.
fn unique() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("file-{now}-{}-{number}", std::process::id())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_files::{assert_private, link_file, link_folder};

    fn files() -> (tempfile::TempDir, DraftFiles) {
        let root = tempfile::tempdir().unwrap();
        let files = DraftFiles::new(&DataDirectory::resolve(root.path()).unwrap());
        (root, files)
    }

    fn count(files: &DraftFiles) -> usize {
        fs::read_dir(&files.directory).map_or(0, Iterator::count)
    }

    #[test]
    fn a_copy_is_private_and_reads_back() {
        let (_root, files) = files();
        let mut copied = files.copy(&mut &b"plan"[..], 4, &|| true).unwrap();
        assert_eq!(copied.size(), 4);
        let name = copied.keep().to_owned();
        drop(copied);
        let mut file = files.open(&name).unwrap();
        assert_private(&files.directory.join(&name));
        assert_private(&files.directory);
        let mut text = String::new();
        file.read_to_string(&mut text).unwrap();
        assert_eq!(text, "plan");
        files.remove(&[name.clone(), name.clone()]);
        assert!(files.open(&name).is_err());
    }

    #[test]
    fn what_fails_or_is_stopped_leaves_nothing() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("broken"))
            }
        }
        let (_root, files) = files();
        assert!(matches!(
            files.copy(&mut &b"plans"[..], 4, &|| true),
            Err(CopyError::TooLarge { limit: 4 })
        ));
        assert!(matches!(
            files.copy(&mut Broken, 4, &|| true),
            Err(CopyError::Read(_))
        ));
        assert!(matches!(
            files.copy(&mut &b"plan"[..], 4, &|| false),
            Err(CopyError::Stopped)
        ));
        let mut unused = files.copy(&mut &b"plan"[..], 4, &|| true).unwrap();
        unused.keep();
        unused.release();
        drop(unused);
        assert_eq!(count(&files), 0);
    }

    #[test]
    fn only_a_copy_that_is_there_has_a_place() {
        let (root, files) = files();
        let mut kept = files.copy(&mut &b"plan"[..], 4, &|| true).unwrap();
        let name = kept.keep().to_owned();
        assert_eq!(fs::read(files.place_of(&name).unwrap()).unwrap(), b"plan");
        assert!(matches!(
            files.place_of("../other"),
            Err(StoreError::InvalidRow { .. })
        ));
        let own = root.path().join("own");
        fs::write(&own, "the user's").unwrap();
        let link = "file-20261222-1";
        link_file(&own, &files.directory.join(link)).unwrap();
        assert!(files.place_of(link).is_err());
        fs::remove_file(files.place_of(&name).unwrap()).unwrap();
        assert!(matches!(
            files.place_of(&name),
            Err(StoreError::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound
        ));
    }

    #[test]
    fn nothing_behind_a_linked_directory_is_touched() {
        let (root, files) = files();
        let elsewhere = root.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        let name = "file-20261222-1";
        fs::write(elsewhere.join(name), "the user's").unwrap();
        link_folder(&elsewhere, &files.directory).unwrap();
        let refused = |error: StoreError| matches!(error, StoreError::SymbolicLink { .. });
        assert!(refused(files.sweep(&HashSet::new()).unwrap_err()));
        assert!(refused(files.open(name).unwrap_err()));
        assert!(refused(files.place_of(name).unwrap_err()));
        assert!(refused(files.begin().unwrap_err()));
        files.remove(&[name.to_owned()]);
        assert!(elsewhere.join(name).exists());
    }

    #[test]
    fn only_our_files_that_nothing_names_are_swept() {
        let (_root, files) = files();
        files.sweep(&HashSet::new()).unwrap();
        let mut names = Vec::new();
        for _ in 0..2 {
            let mut copied = files.copy(&mut &b"x"[..], 4, &|| true).unwrap();
            names.push(copied.keep().to_owned());
        }
        fs::write(files.directory.join("notes.txt"), "the user's").unwrap();
        files.sweep(&HashSet::from([names[0].clone()])).unwrap();
        assert!(files.open(&names[0]).is_ok());
        assert!(files.open(&names[1]).is_err());
        assert!(files.directory.join("notes.txt").exists());
    }

    #[test]
    fn a_name_written_by_hand_leads_nowhere() {
        let (_root, files) = files();
        for name in [
            "../mail.db",
            "/etc/passwd",
            "",
            "file-",
            "file-1/2",
            "notes.txt",
        ] {
            assert!(
                matches!(files.open(name), Err(StoreError::InvalidRow { .. })),
                "{name}"
            );
        }
        // Refused, not followed.
        files.remove(&["../mail.db".to_owned()]);
    }
}
