//! The file of a backup: written beside its place, flushed, read again from the disk, and only then [put there](Written::put) by
//! renaming. So an older backup under that name goes only for one that is good, and whatever failed leaves no file that somebody
//! could take for a backup.
//!
//! Where nothing may be made beside it, it is written directly, but only over nothing: a write that is cut off there would
//! take an older backup along, so that one stays and the new one goes elsewhere.
//!
//! What a program that was killed left beside a backup is removed before the next one goes into that folder. The file that is
//! being written is locked, so another my-mail doesn't take it for such a rest.

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read as _, Seek as _, Write as _};
use std::path::{Path, PathBuf};

use my_mail_system::private::{self, Readers};
use my_mail_system::replace;

/// How our files beside a backup are called: this, a UUID, and [`REST_ENDS`]. Files that are saved from mail have other names.
const REST_BEGINS: &str = ".my-mail-key-";
const REST_ENDS: &str = ".part";

/// More than any backup has.
const LARGEST: u64 = 12 * 1024 * 1024;

/// Why there is no file. The key is as before, and so is the date of its last backup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum NotWritten {
    #[error("the disk is full")]
    DiskFull,
    #[error("it may not be written there")]
    NotAllowed,
    #[error("the folder isn't there")]
    NoFolder,
    /// Or it couldn't be read again.
    #[error("the file could not be written: {0}")]
    Other(ErrorKind),
}

impl From<io::Error> for NotWritten {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Self::DiskFull,
            ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => Self::NotAllowed,
            ErrorKind::NotFound | ErrorKind::NotADirectory => Self::NoFolder,
            kind => Self::Other(kind),
        }
    }
}

/// A backup on the disk that isn't in its place yet. It goes away unless it is [put](Self::put) there.
#[derive(Debug)]
pub(super) struct Written {
    /// Open, and locked while it is beside its place. None once it belongs there.
    file: Option<File>,
    path: PathBuf,
    /// Where it belongs, if it isn't there already.
    to: Option<PathBuf>,
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Result<T, NotWritten> {
    let done = tokio::task::spawn_blocking(work).await;
    Ok(done.unwrap_or_else(|_| Err(io::Error::other("the work on the file was stopped")))?)
}

/// Puts the bytes into a new file.
type Pour = fn(&mut File, &[u8]) -> io::Result<()>;

fn pour(file: &mut File, bytes: &[u8]) -> io::Result<()> {
    file.write_all(bytes)
}

/// Writes a backup. The user chose the place, and agreed if something was there.
pub(super) async fn write(to: PathBuf, bytes: Vec<u8>) -> Result<Written, NotWritten> {
    write_with(to, bytes, pour).await
}

async fn write_with(to: PathBuf, bytes: Vec<u8>, pour: Pour) -> Result<Written, NotWritten> {
    blocking(move || {
        let mut written = match Written::beside(&to) {
            Err(error) if error.kind() == ErrorKind::PermissionDenied => Written::directly(to)?,
            made => made?,
        };
        if let Some(file) = &mut written.file {
            pour(file, &bytes)?;
            file.sync_all()?;
        }
        Ok(written)
    })
    .await
}

/// Whether we call a file beside a backup so.
fn is_our_rest(name: &str) -> bool {
    let id = name
        .strip_prefix(REST_BEGINS)
        .and_then(|name| name.strip_suffix(REST_ENDS));
    // As it is written there, and in no other of its forms.
    id.is_some_and(|id| uuid::Uuid::try_parse(id).is_ok_and(|uuid| uuid.to_string() == id))
}

/// Removes what was left in `folder` when a my-mail was killed in the middle of a backup, and nothing else.
fn clear_rests(folder: &Path) {
    // A folder that can't be listed can still take a backup.
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let is_rest = entry.file_name().to_str().is_some_and(is_our_rest)
            && entry.file_type().is_ok_and(|kind| kind.is_file());
        if !is_rest {
            continue;
        }
        // One that is locked is being written; where files can't be locked, that can't be told.
        let path = entry.path();
        let removed = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .and_then(|file| file.try_lock().map_err(io::Error::from))
            .and_then(|()| fs::remove_file(&path));
        if let Err(error) = removed {
            tracing::debug!(kind = %error.kind(), "what was left of a backup stays");
        }
    }
}

impl Written {
    /// A new file beside `to`. It is under a passphrase, and all the same nobody else's.
    fn beside(to: &Path) -> io::Result<Self> {
        let folder = to.parent().ok_or(ErrorKind::NotFound)?;
        clear_rests(folder);
        let path = folder.join(format!("{REST_BEGINS}{}{REST_ENDS}", uuid::Uuid::new_v4()));
        let mut options = OpenOptions::new();
        options.read(true).write(true).create_new(true);
        let file = private::open(&path, &mut options, Readers::User)?;
        // Another my-mail that clears here just now could still take it: then it can't be put into its place, and what is
        // there stays. A disk without locks has nothing cleared either.
        if let Err(error) = file.try_lock() {
            tracing::debug!(%error, "a backup is written without a lock");
        }
        Ok(Self {
            file: Some(file),
            path,
            to: Some(to.to_owned()),
        })
    }

    /// The place itself, if nothing is in it.
    fn directly(path: PathBuf) -> io::Result<Self> {
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        let file = private::open(&path, &mut options, Readers::User)?;
        if file.metadata()?.len() > 0 {
            return Err(ErrorKind::PermissionDenied.into());
        }
        Ok(Self {
            file: Some(file),
            path,
            to: None,
        })
    }

    /// What the disk has now.
    pub(super) async fn read(&self) -> Result<Vec<u8>, NotWritten> {
        let file = self.file.as_ref().map(File::try_clone);
        blocking(move || {
            // Through the same file: a lock keeps others out on some systems.
            let mut file = file.unwrap_or_else(|| Err(ErrorKind::NotFound.into()))?;
            file.rewind()?;
            let mut bytes = Vec::new();
            file.take(LARGEST).read_to_end(&mut bytes)?;
            Ok(bytes)
        })
        .await
    }

    /// Puts it into its place, now that it is known to be good.
    pub(super) async fn put(mut self) -> Result<(), NotWritten> {
        blocking(move || {
            let Some(to) = self.to.take() else {
                drop(self.file.take());
                return Ok(());
            };
            replace::rename(&self.path, &to)?;
            drop(self.file.take());
            private::flush_folder(to.parent().ok_or(ErrorKind::NotFound)?)
        })
        .await
    }
}

impl Drop for Written {
    fn drop(&mut self) {
        let Some(file) = self.file.take() else {
            return;
        };
        // Where it can't be removed, at least nobody takes a part for a backup.
        let emptied = file.set_len(0);
        drop(file);
        match fs::remove_file(&self.path) {
            Err(error) if error.kind() != ErrorKind::NotFound && emptied.is_err() => {
                tracing::warn!(kind = %error.kind(), "what is left of a backup could not be removed");
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(folder: &Path) -> Vec<String> {
        let files = fs::read_dir(folder).unwrap();
        files
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    #[tokio::test]
    async fn an_older_one_goes_only_for_one_that_was_put_there() {
        let folder = tempfile::tempdir().unwrap();
        let to = folder.path().join("key.asc");
        fs::write(&to, "an older backup").unwrap();
        let written = write(to.clone(), b"one".to_vec()).await.unwrap();
        assert_eq!(written.read().await.unwrap(), b"one");
        drop(written);
        assert_eq!(names(folder.path()), ["key.asc"]);
        assert_eq!(fs::read(&to).unwrap(), b"an older backup");
        let written = write(to.clone(), b"two".to_vec()).await.unwrap();
        written.put().await.unwrap();
        assert_eq!(names(folder.path()), ["key.asc"]);
        assert_eq!(fs::read(&to).unwrap(), b"two");
    }

    #[tokio::test]
    async fn why_it_was_not_written() {
        let folder = tempfile::tempdir().unwrap();
        let to = folder.path().join("none").join("key.asc");
        let failed = write(to, b"x".to_vec()).await.unwrap_err();
        assert_eq!(failed, NotWritten::NoFolder);
        for (kind, why) in [
            (ErrorKind::StorageFull, NotWritten::DiskFull),
            (ErrorKind::QuotaExceeded, NotWritten::DiskFull),
            (ErrorKind::ReadOnlyFilesystem, NotWritten::NotAllowed),
            (ErrorKind::NotFound, NotWritten::NoFolder),
            (
                ErrorKind::Interrupted,
                NotWritten::Other(ErrorKind::Interrupted),
            ),
        ] {
            assert_eq!(NotWritten::from(io::Error::from(kind)), why);
        }
    }

    /// Half of it, and then the disk is full.
    fn half(file: &mut File, bytes: &[u8]) -> io::Result<()> {
        file.write_all(&bytes[..bytes.len() / 2])?;
        Err(ErrorKind::StorageFull.into())
    }

    #[tokio::test]
    async fn a_write_that_is_cut_off_leaves_the_older_one() {
        let folder = tempfile::tempdir().unwrap();
        let to = folder.path().join("key.asc");
        fs::write(&to, "an older backup").unwrap();
        let failed = write_with(to.clone(), b"a new one".to_vec(), half).await;
        assert_eq!(failed.unwrap_err(), NotWritten::DiskFull);
        assert_eq!(names(folder.path()), ["key.asc"]);
        assert_eq!(fs::read(&to).unwrap(), b"an older backup");
    }

    /// The place can't be taken: the older one, here a folder, stays, and nothing is beside it.
    #[tokio::test]
    async fn a_place_that_cannot_be_replaced_stays() {
        let folder = tempfile::tempdir().unwrap();
        let to = folder.path().join("key.asc");
        fs::create_dir(&to).unwrap();
        fs::write(to.join("older"), "older").unwrap();
        let written = write(to.clone(), b"new".to_vec()).await.unwrap();
        written.put().await.unwrap_err();
        assert_eq!(names(folder.path()), ["key.asc"]);
        assert_eq!(fs::read(to.join("older")).unwrap(), b"older");
    }

    #[tokio::test]
    async fn what_a_killed_one_left_goes_and_nothing_else() {
        let folder = tempfile::tempdir().unwrap();
        let place = |name: &str| folder.path().join(name);
        let id = "0d9b7a52-6a0c-4f6e-9a3e-0f3f1b1c2d3e";
        let rest = format!("{REST_BEGINS}{id}{REST_ENDS}");
        let mut others = vec![
            format!(".my-mail-{id}.part"),
            format!("{REST_BEGINS}notes{REST_ENDS}"),
            format!("{REST_BEGINS}{}{REST_ENDS}", id.replace('-', "")),
            format!("{rest}.bak"),
            "photos.part".to_owned(),
        ];
        for name in others.iter().chain([&rest]) {
            fs::write(place(name), "x").unwrap();
        }
        // my-mail writes the number in small letters only. Where names don't differ by them, this is the rest itself.
        let in_capitals = format!("{REST_BEGINS}{}{REST_ENDS}", id.to_uppercase());
        if !place(&in_capitals).exists() {
            fs::write(place(&in_capitals), "x").unwrap();
            others.push(in_capitals);
        }
        let named_so = format!("{REST_BEGINS}1{}{REST_ENDS}", &id[1..]);
        fs::create_dir(place(&named_so)).unwrap();
        // One that another my-mail is writing just now.
        let writes = write(place("other.asc"), b"other".to_vec()).await.unwrap();

        let written = write(place("key.asc"), b"new".to_vec()).await.unwrap();
        written.put().await.unwrap();
        assert!(!place(&rest).exists());
        writes.put().await.unwrap();
        others.extend([named_so, "key.asc".to_owned(), "other.asc".to_owned()]);
        others.sort();
        let mut there = names(folder.path());
        there.sort();
        assert_eq!(there, others);
        assert_eq!(fs::read(place("other.asc")).unwrap(), b"other");
    }

    /// A folder in which nothing new may be made, with files in it that may be written.
    #[cfg(unix)]
    #[tokio::test]
    async fn where_nothing_may_be_beside_it_only_an_empty_file_is_written() {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = tempfile::tempdir().unwrap();
        let may = |mode| fs::set_permissions(folder.path(), fs::Permissions::from_mode(mode));
        let (older, empty) = (folder.path().join("older"), folder.path().join("empty"));
        fs::write(&older, "an older backup").unwrap();
        fs::write(&empty, "").unwrap();
        may(0o500).unwrap();

        // Cut off in the middle it would be neither the older nor the new one.
        let refused = write(older.clone(), b"new".to_vec()).await.unwrap_err();
        assert_eq!(refused, NotWritten::NotAllowed);
        assert_eq!(fs::read(&older).unwrap(), b"an older backup");

        let failed = write_with(empty.clone(), b"new".to_vec(), half).await;
        assert_eq!(failed.unwrap_err(), NotWritten::DiskFull);
        assert_eq!(fs::read(&empty).unwrap(), b"", "no half of a backup");

        let written = write(empty.clone(), b"new".to_vec()).await.unwrap();
        assert_eq!(written.read().await.unwrap(), b"new");
        written.put().await.unwrap();
        assert_eq!(fs::read(&empty).unwrap(), b"new");
        may(0o700).unwrap();
        assert_eq!(names(folder.path()).len(), 2);
    }
}
