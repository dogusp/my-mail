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
use std::fs;
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use my_mail_system::replace;
use sha2::{Digest as _, Sha256};

use crate::files::{self, DataDirectory};
use crate::paths::Beside;
use crate::{StoreError, system};

/// What the name of a file still being written starts with.
const INCOMING: &str = "incoming-";

/// How old an unfinished file of another run is before it counts as left behind.
const ABANDONED_AFTER: Duration = Duration::from_mins(10);

/// Whether something in the directory can be ours: `<two digits>/<hash>`, or a file that was not finished.
pub(crate) fn is_name(name: &str) -> bool {
    let digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_hexdigit());
    name.starts_with(INCOMING) || (matches!(name.len(), 2 | 64) && digits(name))
}

/// A file's name: the SHA-256 of its content.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Hash(pub(crate) [u8; 32]);

impl Hash {
    pub(crate) fn of(content: &[u8]) -> Self {
        Self(Sha256::digest(content).into())
    }

    pub(crate) fn hex(self) -> String {
        self.0.iter().fold(String::new(), |mut text, byte| {
            // Writing to a string cannot fail.
            let _ = write!(text, "{byte:02x}");
            text
        })
    }

    pub(crate) fn from_hex(text: &str) -> Option<Self> {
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
    data: DataDirectory,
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
    pub(crate) fn new(data: DataDirectory) -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Self {
            directory: data.beside(Beside::Contents),
            data,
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
        self.write_in(content, false)
            .map_err(|error| self.data.name(error))
    }

    /// The same for what no server could say again: it is on the disk when this returns.
    pub(crate) fn write_durably(&self, content: &[u8]) -> Result<Incoming, StoreError> {
        self.write_in(content, true)
            .map_err(|error| self.data.name(error))
    }

    fn write_in(&self, content: &[u8], is_durable: bool) -> Result<Incoming, StoreError> {
        private_directory(&self.directory)?;
        let number = self.next.fetch_add(1, Ordering::Relaxed);
        let path = self
            .directory
            .join(format!("{INCOMING}{}-{number}", self.run));
        let failed = |error| StoreError::from_io(&path, error);
        let mut file = system::create_new(&path).map_err(failed)?;
        let incoming = Incoming {
            path: path.clone(),
            size: u64::try_from(content.len()).unwrap_or(u64::MAX),
            placed: false,
        };
        file.write_all(content).map_err(failed)?;
        if is_durable {
            file.sync_all().map_err(failed)?;
        }
        Ok(incoming)
    }

    /// Puts a written file under its hash, over one that is there: that one may be broken. On the
    /// store's thread only.
    pub(crate) fn place(&self, incoming: Incoming, hash: Hash) -> Result<(), StoreError> {
        self.place_in(incoming, hash)
            .map_err(|error| self.data.name(error))
    }

    fn place_in(&self, mut incoming: Incoming, hash: Hash) -> Result<(), StoreError> {
        let place = self.place_of(hash);
        if let Some(directory) = place.parent() {
            private_directory(directory)?;
        }
        replace::rename(&incoming.path, &place)
            .map_err(|error| StoreError::from_io(&place, error))?;
        incoming.placed = true;
        Ok(())
    }

    /// The content named `hash`; `None` when it is not there or is not what its name says.
    pub(crate) fn read(&self, hash: Hash) -> Result<Option<Vec<u8>>, StoreError> {
        self.read_in(hash).map_err(|error| self.data.name(error))
    }

    fn read_in(&self, hash: Hash) -> Result<Option<Vec<u8>>, StoreError> {
        let place = self.place_of(hash);
        match self.is_ours(&place) {
            Ok(true) => {}
            // A link is not followed, and what is behind one is not there.
            Ok(false) | Err(StoreError::SymbolicLink { .. }) => return Ok(None),
            Err(error) => return Err(error),
        }
        let mut file = match system::open(&place) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) if system::is_link(&error) => return Ok(None),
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
        self.remove_in(hash).map_err(|error| self.data.name(error))
    }

    fn remove_in(&self, hash: Hash) -> Result<(), StoreError> {
        let place = self.place_of(hash);
        if !self.is_ours(&place)? {
            return Ok(());
        }
        match fs::remove_file(&place) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                Err(StoreError::from_io(&place, error))
            }
            _ => Ok(()),
        }
    }

    /// Whether the directories `place` is in are there; one that is a link is refused.
    fn is_ours(&self, place: &Path) -> Result<bool, StoreError> {
        Ok(is_directory(&self.directory)? && place.parent().map_or(Ok(false), is_directory)?)
    }

    /// Every content there is a file for. Files an earlier run never finished are removed on the way,
    /// and what is not ours is left alone.
    pub(crate) fn list(&self) -> Result<Vec<Hash>, StoreError> {
        self.list_in().map_err(|error| self.data.name(error))
    }

    fn list_in(&self) -> Result<Vec<Hash>, StoreError> {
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

/// Whether `directory` is there and a directory. A link to one is refused, like where it is written to:
/// what lies behind it is not the store's.
pub(crate) fn is_directory(directory: &Path) -> Result<bool, StoreError> {
    match fs::symlink_metadata(directory) {
        Ok(metadata) if metadata.is_symlink() => Err(StoreError::SymbolicLink {
            path: directory.to_path_buf(),
        }),
        Ok(metadata) => Ok(metadata.is_dir()),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(false)
        }
        Err(error) => Err(StoreError::from_io(directory, error)),
    }
}

/// What is in `directory`: paths and names (those that are text). Nothing when it does not exist
/// or is no directory; a link to one is refused.
fn entries(directory: &Path) -> Result<Vec<(PathBuf, String)>, StoreError> {
    if !is_directory(directory)? {
        return Ok(Vec::new());
    }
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
    match system::create_directory(directory, false) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(failed(error)),
        _ => {}
    }
    // Says so of a link; opened as a directory, it would only be "not a directory".
    is_directory(directory)?;
    let opened =
        system::open_directory(directory).map_err(|error| files::refuse_link(directory, error))?;
    let metadata = opened.metadata().map_err(failed)?;
    files::require_owner(directory, &opened, &metadata)?;
    system::tighten(&opened, &metadata).map_err(failed)
}

#[cfg(test)]
mod tests {
    use std::fs::File;

    use super::*;
    use crate::test_files::{assert_private, link_file, link_folder, open_up, remove_folder_link};

    fn contents() -> (tempfile::TempDir, Contents) {
        let directory = tempfile::tempdir().unwrap();
        let contents = Contents::new(DataDirectory::resolve(directory.path()).unwrap());
        (directory, contents)
    }

    fn keep(contents: &Contents, content: &[u8]) -> Hash {
        let hash = Hash::of(content);
        contents
            .place(contents.write(content).unwrap(), hash)
            .unwrap();
        hash
    }

    #[test]
    fn what_was_written_is_read_and_removed() {
        let (_directory, contents) = contents();
        assert_eq!(contents.list().unwrap().len(), 0);
        let hash = keep(&contents, b"words");
        assert_eq!(contents.read(hash).unwrap().unwrap(), b"words");
        assert_eq!(contents.list().unwrap().len(), 1);
        let place = contents.place_of(hash);
        assert_private(&place);
        assert_private(place.parent().unwrap());
        assert_private(&contents.directory);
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
        link_file(&elsewhere, &contents.place_of(hash)).unwrap();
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
        let before = Contents::new(DataDirectory::resolve(directory.path()).unwrap());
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
    fn errors_name_the_directory_as_it_was_given() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("disk")).unwrap();
        let given = root.path().join("given");
        link_folder(Path::new("disk"), &given).unwrap();
        let contents = Contents::new(DataDirectory::resolve(&given).unwrap());
        let hash = Hash::of(b"text");
        contents
            .place(contents.write(b"text").unwrap(), hash)
            .unwrap();
        assert_eq!(contents.read(hash).unwrap().unwrap(), b"text");

        // A directory where the file should be.
        let place = contents.place_of(hash);
        contents.remove(hash).unwrap();
        fs::create_dir(&place).unwrap();
        let inside = Beside::Contents.below(&given);
        for error in [
            contents.read(hash).unwrap_err(),
            contents.remove(hash).unwrap_err(),
            contents
                .place(contents.write(b"text").unwrap(), hash)
                .unwrap_err(),
        ] {
            assert!(error.path().unwrap().starts_with(&inside), "{error:?}");
        }

        // And one where the directory should be.
        fs::remove_dir_all(&contents.directory).unwrap();
        fs::write(&contents.directory, b"").unwrap();
        let error = contents.write(b"text").unwrap_err();
        assert_eq!(error.path(), Some(inside.as_path()), "{error:?}");
    }

    #[test]
    fn a_directory_that_is_a_link_is_refused_and_an_open_one_is_closed() {
        let (directory, contents) = contents();
        let elsewhere = directory.path().join("elsewhere");
        let hash = keep(&contents, b"words");
        fs::rename(&contents.directory, &elsewhere).unwrap();
        fs::write(elsewhere.join("incoming-1-1-0"), b"x").unwrap();
        let long_ago = SystemTime::now() - 2 * ABANDONED_AFTER;
        let abandoned = File::options()
            .write(true)
            .open(elsewhere.join("incoming-1-1-0"));
        abandoned.unwrap().set_modified(long_ago).unwrap();
        link_folder(&elsewhere, &contents.directory).unwrap();
        let refused = |error: StoreError| matches!(error, StoreError::SymbolicLink { .. });
        let there = || fs::read_dir(&elsewhere).unwrap().count();
        assert!(refused(contents.list().unwrap_err()));
        assert!(refused(contents.remove(hash).unwrap_err()));
        assert_eq!(contents.read(hash).unwrap(), None);
        assert_eq!(there(), 2, "nothing behind the link was touched");
        // The same for one of the directories in it.
        remove_folder_link(&contents.directory).unwrap();
        fs::create_dir(&contents.directory).unwrap();
        let shelf = contents.place_of(hash).parent().unwrap().to_path_buf();
        link_folder(&elsewhere.join(shelf.file_name().unwrap()), &shelf).unwrap();
        assert!(refused(contents.list().unwrap_err()));
        assert!(refused(contents.remove(hash).unwrap_err()));
        assert_eq!(contents.read(hash).unwrap(), None);
        fs::remove_dir_all(&contents.directory).unwrap();
        link_folder(&elsewhere, &contents.directory).unwrap();
        let error = contents.write(b"words").unwrap_err();
        assert!(
            matches!(
                error,
                StoreError::SymbolicLink { .. } | StoreError::Io { .. }
            ),
            "{error:?}"
        );
        remove_folder_link(&contents.directory).unwrap();
        fs::create_dir(&contents.directory).unwrap();
        open_up(&contents.directory);
        keep(&contents, b"words");
        assert_private(&contents.directory);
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
