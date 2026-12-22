//! The files beside the database: message bodies and inline pictures, each named by the SHA-256
//! of what is in it.
//!
//! `bodies/<first two digits>/<hash>`, directories `0700` and files `0600`, like the database
//! (ARCHITECTURE §6). A file is written under a name of its own (`incoming-…`) and renamed when it
//! is whole, so there is never half a file under a hash. Nothing is flushed to the disk by force:
//! whoever reads a file checks its hash ([`Contents::read`]), and one that a power cut left broken
//! counts as not there and is fetched again.
//!
//! **Who may touch what.** Writing and reading happen on Tokio's blocking pool, away from the
//! store's thread. Renaming into place and removing happen on the store's thread, with the rows
//! that name the file, so no file is removed while a row for it is being written.

use std::fmt::Write as _;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest as _, Sha256};

use crate::StoreError;
use crate::files::{self, DIRECTORY_MODE, FILE_MODE};

/// The directory's name, next to the database.
pub(crate) const DIRECTORY_NAME: &str = "bodies";

/// What the name of a file still being written starts with.
const INCOMING: &str = "incoming-";

/// How old an unfinished file of another run is before it counts as left behind.
const ABANDONED_AFTER: Duration = Duration::from_mins(10);

/// A file's name: the SHA-256 of its content.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Hash(pub(crate) [u8; 32]);

impl Hash {
    pub(crate) fn of(content: &[u8]) -> Self {
        Self(Sha256::digest(content).into())
    }

    fn hex(self) -> String {
        self.0.iter().fold(String::new(), |mut text, byte| {
            // Writing to a string cannot fail.
            let _ = write!(text, "{byte:02x}");
            text
        })
    }

    fn from_hex(text: &str) -> Option<Self> {
        if text.len() != 64 || !text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return None;
        }
        let mut hash = [0; 32];
        for (byte, digits) in hash.iter_mut().zip(text.as_bytes().chunks(2)) {
            *byte = u8::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()?;
        }
        Some(Self(hash))
    }
}

/// The directory of the contents.
#[derive(Debug)]
pub(crate) struct Contents {
    directory: PathBuf,
    /// Tells this run's unfinished files from an earlier one's.
    run: String,
    next: AtomicU64,
}

/// A file written and not yet in its place. Dropped before that, it is removed.
#[derive(Debug)]
pub(crate) struct Incoming {
    path: PathBuf,
    pub(crate) size: u64,
    placed: bool,
}

impl Drop for Incoming {
    fn drop(&mut self) {
        if !self.placed
            && let Err(error) = fs::remove_file(&self.path)
        {
            // The next start's clean-up finds it.
            tracing::warn!(kind = ?error.kind(), "an unfinished file could not be removed");
        }
    }
}

impl Contents {
    /// The contents beside the database in `data`. Nothing is created before the first file is written.
    pub(crate) fn new(data: &Path) -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Self {
            directory: data.join(DIRECTORY_NAME),
            run: format!("{}-{}", std::process::id(), now.as_nanos()),
            next: AtomicU64::new(0),
        }
    }

    fn place_of(&self, hash: Hash) -> PathBuf {
        let name = hash.hex();
        self.directory.join(&name[..2]).join(name)
    }

    /// Writes `content` to a file of its own, to be put in its [place](Self::place) later.
    pub(crate) fn write(&self, content: &[u8]) -> Result<Incoming, StoreError> {
        private_directory(&self.directory)?;
        let number = self.next.fetch_add(1, Ordering::Relaxed);
        let path = self
            .directory
            .join(format!("{INCOMING}{}-{number}", self.run));
        let failed = |error| StoreError::from_io(&path, error);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(FILE_MODE)
            .open(&path)
            .map_err(failed)?;
        let incoming = Incoming {
            path: path.clone(),
            size: u64::try_from(content.len()).unwrap_or(u64::MAX),
            placed: false,
        };
        file.write_all(content).map_err(failed)?;
        Ok(incoming)
    }

    /// Puts a written file under its hash, over one that is there: that one may be broken. On the
    /// store's thread only.
    pub(crate) fn place(&self, mut incoming: Incoming, hash: Hash) -> Result<(), StoreError> {
        let place = self.place_of(hash);
        if let Some(directory) = place.parent() {
            private_directory(directory)?;
        }
        fs::rename(&incoming.path, &place).map_err(|error| StoreError::from_io(&place, error))?;
        incoming.placed = true;
        Ok(())
    }

    /// The content named `hash`; `None` when it is not there or is not what its name says.
    pub(crate) fn read(&self, hash: Hash) -> Result<Option<Vec<u8>>, StoreError> {
        let place = self.place_of(hash);
        let opened = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&place);
        let mut file: File = match opened {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) if error.raw_os_error() == Some(libc::ELOOP) => return Ok(None),
            Err(error) => return Err(StoreError::from_io(&place, error)),
        };
        let mut content = Vec::new();
        file.read_to_end(&mut content)
            .map_err(|error| StoreError::from_io(&place, error))?;
        Ok((Hash::of(&content) == hash).then_some(content))
    }

    /// Removes the file named `hash`; one that is not there is removed already. On the store's
    /// thread only.
    pub(crate) fn remove(&self, hash: Hash) -> Result<(), StoreError> {
        let place = self.place_of(hash);
        match fs::remove_file(&place) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                Err(StoreError::from_io(&place, error))
            }
            _ => Ok(()),
        }
    }

    /// Every content there is a file for. Files an earlier run never finished are removed on the way,
    /// and what is not ours is left alone.
    pub(crate) fn list(&self) -> Result<Vec<Hash>, StoreError> {
        let mut found = Vec::new();
        for (path, name) in entries(&self.directory)? {
            if name.starts_with(INCOMING) {
                self.remove_abandoned(&path, &name);
            } else if name.len() == 2 {
                found.extend(
                    entries(&path)?
                        .iter()
                        .filter(|(_, file)| file.starts_with(&name))
                        .filter_map(|(_, file)| Hash::from_hex(file)),
                );
            }
        }
        Ok(found)
    }

    fn remove_abandoned(&self, path: &Path, name: &str) {
        let ours = name[INCOMING.len()..].starts_with(&self.run);
        let old = fs::symlink_metadata(path)
            .and_then(|metadata| metadata.modified())
            .is_ok_and(|written| written.elapsed().is_ok_and(|age| age > ABANDONED_AFTER));
        if !ours
            && old
            && let Err(error) = fs::remove_file(path)
        {
            tracing::warn!(kind = ?error.kind(), "an unfinished file could not be removed");
        }
    }
}

/// What is in `directory`: paths and names (those that are text). Nothing when it does not exist
/// or is no directory.
fn entries(directory: &Path) -> Result<Vec<(PathBuf, String)>, StoreError> {
    let failed = |error| StoreError::from_io(directory, error);
    let listing = match fs::read_dir(directory) {
        Ok(listing) => listing,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(Vec::new());
        }
        Err(error) => return Err(failed(error)),
    };
    let mut found = Vec::new();
    for entry in listing {
        let entry = entry.map_err(failed)?;
        if let Ok(name) = entry.file_name().into_string() {
            found.push((entry.path(), name));
        }
    }
    Ok(found)
}

/// Makes `directory` unless it is there, and checks that it is a directory of the user's own, not
/// a link to somewhere else, and closed to others.
pub(crate) fn private_directory(directory: &Path) -> Result<(), StoreError> {
    let failed = |error| StoreError::from_io(directory, error);
    match DirBuilder::new().mode(DIRECTORY_MODE).create(directory) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(failed(error)),
        _ => {}
    }
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(directory)
        .map_err(|error| files::refuse_link(directory, error))?;
    let metadata = opened.metadata().map_err(failed)?;
    files::require_owner(directory, &metadata)?;
    files::tighten(&opened, metadata.mode()).map_err(failed)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    use super::*;

    fn contents() -> (tempfile::TempDir, Contents) {
        let directory = tempfile::tempdir().unwrap();
        let contents = Contents::new(directory.path());
        (directory, contents)
    }

    fn keep(contents: &Contents, content: &[u8]) -> Hash {
        let hash = Hash::of(content);
        contents
            .place(contents.write(content).unwrap(), hash)
            .unwrap();
        hash
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o7777
    }

    #[test]
    fn what_was_written_is_read_and_removed() {
        let (_directory, contents) = contents();
        assert_eq!(contents.list().unwrap().len(), 0);
        let hash = keep(&contents, b"words");
        assert_eq!(contents.read(hash).unwrap().unwrap(), b"words");
        assert_eq!(contents.list().unwrap().len(), 1);
        let place = contents.place_of(hash);
        assert_eq!(mode(&place), 0o600);
        assert_eq!(mode(place.parent().unwrap()), 0o700);
        assert_eq!(mode(&contents.directory), 0o700);
        contents.remove(hash).unwrap();
        contents.remove(hash).unwrap();
        assert_eq!(contents.read(hash).unwrap(), None);
    }

    #[test]
    fn a_file_that_is_not_what_its_name_says_is_not_there() {
        let (_directory, contents) = contents();
        let hash = keep(&contents, b"words");
        fs::write(contents.place_of(hash), b"wor").unwrap();
        assert_eq!(contents.read(hash).unwrap(), None);
        // Kept again, it is whole again.
        assert_eq!(keep(&contents, b"words"), hash);
        assert!(contents.read(hash).unwrap().is_some());
        // A link is never followed, whatever it leads to.
        let elsewhere = contents.directory.join("elsewhere");
        fs::rename(contents.place_of(hash), &elsewhere).unwrap();
        symlink(&elsewhere, contents.place_of(hash)).unwrap();
        assert_eq!(contents.read(hash).unwrap(), None);
    }

    #[test]
    fn a_file_that_was_never_placed_goes() {
        let (_directory, contents) = contents();
        let incoming = contents.write(b"words").unwrap();
        let path = incoming.path.clone();
        assert!(path.exists());
        drop(incoming);
        assert!(!path.exists());
    }

    #[test]
    fn only_what_an_earlier_run_abandoned_is_cleaned_up() {
        let (directory, contents) = contents();
        let running = contents.write(b"now").unwrap();
        let before = Contents::new(directory.path());
        let (old, recent) = (before.write(b"old").unwrap(), before.write(b"new").unwrap());
        let long_ago = SystemTime::now() - 2 * ABANDONED_AFTER;
        for incoming in [&running, &old] {
            let file = File::options().write(true).open(&incoming.path).unwrap();
            file.set_modified(long_ago).unwrap();
        }
        fs::write(contents.directory.join("notes.txt"), b"the user's").unwrap();
        assert_eq!(contents.list().unwrap().len(), 0);
        assert!(running.path.exists() && recent.path.exists() && !old.path.exists());
        assert!(contents.directory.join("notes.txt").exists());
    }

    #[test]
    fn a_directory_that_is_a_link_is_refused_and_an_open_one_is_closed() {
        let (directory, contents) = contents();
        let elsewhere = directory.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        symlink(&elsewhere, &contents.directory).unwrap();
        let error = contents.write(b"words").unwrap_err();
        assert!(
            matches!(
                error,
                StoreError::SymbolicLink { .. } | StoreError::Io { .. }
            ),
            "{error:?}"
        );
        fs::remove_file(&contents.directory).unwrap();
        fs::create_dir(&contents.directory).unwrap();
        fs::set_permissions(&contents.directory, fs::Permissions::from_mode(0o755)).unwrap();
        keep(&contents, b"words");
        assert_eq!(mode(&contents.directory), 0o700);
    }

    #[test]
    fn hashes_have_one_name() {
        let hash = Hash::of(b"");
        assert_eq!(
            hash.hex(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(Hash::from_hex(&hash.hex()), Some(hash));
        assert!(Hash::from_hex(&hash.hex().to_uppercase()).is_none());
        assert!(Hash::from_hex("ab").is_none());
    }
}
