//! Attachments, and whole messages, on their way to the user: saved where the user chose, or opened from a private copy.
//!
//! - A file is written beside its place under a name of its own and moved there once it is whole, so
//!   what is at the user's path is never half a file. What is left of one that failed or was stopped goes.
//! - A file to be opened is a copy in a directory only the user can enter, under a safe name and
//!   without permission to run or to write it: what is changed in the application is saved
//!   elsewhere, as with any mail client. The copies go at the next start, a day later, or with their
//!   account.
//! - A program is never opened, by its name or by what it is: the first bytes are looked at too.

use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Read as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use my_mail_graph::{AttachmentId, DownloadError, DownloadProgress, GraphClient, MessageId};
use my_mail_model::{SafeFileName, ServerId};
use tokio::io::AsyncWriteExt as _;

use super::view::{FileProblem, Problem};
use crate::mail::Mailbox;

/// The extensions of programs, scripts, and of what installs them: on Linux, and where a file may
/// be carried to.
const PROGRAMS: &[&str] = &[
    "apk",
    "appimage",
    "application",
    "appx",
    "bash",
    "bat",
    "bin",
    "cmd",
    "com",
    "command",
    "cpl",
    "csh",
    "deb",
    "desktop",
    "dll",
    "dmg",
    "elf",
    "exe",
    "fish",
    "flatpak",
    "flatpakref",
    "flatpakrepo",
    "gadget",
    "hta",
    "inf",
    "jar",
    "jnlp",
    "js",
    "jse",
    "ksh",
    "lnk",
    "lua",
    "mjs",
    "msi",
    "msix",
    "msp",
    "php",
    "pif",
    "pkg",
    "pl",
    "ps1",
    "psm1",
    "py",
    "pyc",
    "pyw",
    "rb",
    "reg",
    "rpm",
    "run",
    "scf",
    "scr",
    "service",
    "sh",
    "snap",
    "so",
    "tcl",
    "url",
    "vb",
    "vbe",
    "vbs",
    "ws",
    "wsf",
    "wsh",
    "xpi",
    "zsh",
];

/// What programs start with: ELF (an `AppImage` too), Windows' `MZ`, a script's interpreter, a
/// desktop entry, a Flatpak reference and repository.
const PROGRAM_STARTS: &[&[u8]] = &[
    b"\x7fELF",
    b"MZ",
    b"#!",
    b"[Desktop Entry]",
    b"[Flatpak Ref]",
    b"[Flatpak Repo]",
];

/// How much larger than it was said to be a file may get: Microsoft's size is not exact, and an
/// attached message is counted without its encoding.
const MARGIN: u64 = 16 * 1024 * 1024;

/// The largest message that is saved: Microsoft takes none of more than 150 MB, and writes it out a
/// third larger.
const MAX_MESSAGE_BYTES: u64 = 512 * 1024 * 1024;

/// How often the progress of a download is told.
const PROGRESS_EVERY: Duration = Duration::from_millis(100);

/// The most names tried for a file of "Save all".
const MOST_NAMES: u32 = 10_000;

/// Whether a file called `name` is a program.
pub(super) fn is_program(name: &SafeFileName) -> bool {
    // Dots and spaces at the end, which some systems ignore, are no extension.
    let name = name.as_str().trim_end_matches(['.', ' ']);
    let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
    PROGRAMS
        .iter()
        .any(|program| extension.eq_ignore_ascii_case(program))
}

fn starts_like_a_program(bytes: &[u8]) -> bool {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let text = bytes.trim_ascii_start();
    PROGRAM_STARTS
        .iter()
        .any(|start| bytes.starts_with(start) || (start[0] == b'[' && text.starts_with(start)))
}

/// Text that names a file no other run and no other download uses.
fn unique() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{}-{now}-{number}", std::process::id())
}

/// Runs file work away from the runtime's threads.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|_| Err(io::Error::other("the work on the file was stopped")))
}

impl FileProblem {
    fn from_io(error: &io::Error) -> Self {
        match error.kind() {
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Self::DiskFull,
            ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => Self::NotAllowed,
            ErrorKind::NotFound | ErrorKind::NotADirectory => Self::NoFolder,
            ErrorKind::FileTooLarge => Self::TooLarge,
            // The error of the system alone: with a path it would name the user's folders.
            kind => Self::Write(kind.to_string()),
        }
    }

    fn from_download(error: &DownloadError) -> Self {
        match error {
            DownloadError::Graph(error) => Self::Fetch(Problem::from_graph(error)),
            DownloadError::TooLarge { .. } => Self::TooLarge,
            DownloadError::Write(error) => Self::from_io(error),
            _ => Self::Write(error.to_string()),
        }
    }
}

/// An attachment to fetch, or a message.
pub(super) struct Wanted {
    pub(super) message: ServerId,
    /// `None`: the message itself.
    pub(super) attachment: Option<ServerId>,
    pub(super) size: u64,
    /// Its bytes, when they are on this computer already.
    pub(super) kept: Option<Vec<u8>>,
}

/// A file that goes with its owner unless it was kept.
struct Partial {
    path: PathBuf,
    kept: bool,
}

impl Partial {
    fn create(path: PathBuf, mode: u32) -> io::Result<(Self, File)> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&path)?;
        Ok((Self { path, kept: false }, file))
    }

    fn keep(mut self) {
        self.kept = true;
    }
}

impl Drop for Partial {
    fn drop(&mut self) {
        if !self.kept
            && let Err(error) = fs::remove_file(&self.path)
            && error.kind() != ErrorKind::NotFound
        {
            tracing::warn!(kind = %error.kind(), "what is left of a download could not be removed");
        }
    }
}

/// Fetches `wanted` into a new file at `path`, whole and on the disk when this returns.
async fn fetch<M: Mailbox>(
    client: &GraphClient<M>,
    wanted: &Wanted,
    path: PathBuf,
    mode: u32,
    progress: &(impl Fn(u64, u64) + Sync),
) -> Result<Partial, FileProblem> {
    let not_found = || FileProblem::Fetch(Problem::not_found());
    let message = MessageId::from_stored(wanted.message.as_str()).ok_or_else(not_found)?;
    let attachment = match &wanted.attachment {
        Some(id) => Some(AttachmentId::from_stored(id.as_str()).ok_or_else(not_found)?),
        None => None,
    };
    let (partial, file) = blocking(move || Partial::create(path, mode))
        .await
        .map_err(|error| FileProblem::from_io(&error))?;
    let mut file = tokio::fs::File::from_std(file);
    if let Some(kept) = &wanted.kept {
        write_kept(&mut file, kept)
            .await
            .map_err(|error| FileProblem::from_io(&error))?;
        return Ok(partial);
    }
    let limit = most_bytes(wanted.size);
    let mut told = tokio::time::Instant::now();
    progress(0, wanted.size);
    let tell = |now: DownloadProgress| {
        if told.elapsed() >= PROGRESS_EVERY {
            told = tokio::time::Instant::now();
            let total = now.total.unwrap_or(wanted.size);
            progress(now.received, total.max(now.received));
        }
    };
    let done = match &attachment {
        Some(attachment) => {
            client
                .download_attachment(&message, attachment, &mut file, limit, tell)
                .await
        }
        None => {
            client
                .download_message(&message, &mut file, MAX_MESSAGE_BYTES, tell)
                .await
        }
    };
    done.map_err(|error| FileProblem::from_download(&error))?;
    file.sync_all()
        .await
        .map_err(|error| FileProblem::from_io(&error))?;
    Ok(partial)
}

async fn write_kept(file: &mut tokio::fs::File, kept: &[u8]) -> io::Result<()> {
    file.write_all(kept).await?;
    file.flush().await?;
    file.sync_all().await
}

/// The most bytes that are taken for an attachment that is said to have `size`.
pub(super) const fn most_bytes(size: u64) -> u64 {
    size.saturating_mul(3).saturating_add(MARGIN)
}

/// Where a file is saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Place {
    /// At this path, in place of what is there: the user was asked.
    At(PathBuf),
    /// In this folder under this name, or the next that is free.
    In(PathBuf, SafeFileName),
}

/// Saves an attachment and says where.
pub(super) async fn save<M: Mailbox>(
    client: &GraphClient<M>,
    wanted: &Wanted,
    place: Place,
    progress: impl Fn(u64, u64) + Sync,
) -> Result<PathBuf, FileProblem> {
    let (to, reserved) = match place {
        Place::At(path) => (path, None),
        Place::In(folder, name) => {
            let reserved = blocking(move || reserve(&folder, &name))
                .await
                .map_err(|error| FileProblem::from_io(&error))?;
            (reserved.path.clone(), Some(reserved))
        }
    };
    let Some(folder) = to.parent().map(Path::to_path_buf) else {
        return Err(FileProblem::NoFolder);
    };
    let beside = folder.join(format!(".my-mail-{}.part", unique()));
    // The user's own file: who may read it is up to the user's umask.
    let partial = fetch(client, wanted, beside, 0o666, &progress).await?;
    let target = to.clone();
    blocking(move || {
        fs::rename(&partial.path, &target)?;
        partial.keep();
        if let Some(reserved) = reserved {
            reserved.keep();
        }
        // The name is on the disk with its folder.
        File::open(&folder)?.sync_all()
    })
    .await
    .map_err(|error| FileProblem::from_io(&error))?;
    Ok(to)
}

/// Takes the first free name in `folder`: `plan.pdf`, `plan (2).pdf`, …
fn reserve(folder: &Path, name: &SafeFileName) -> io::Result<Partial> {
    let name = name.as_str();
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    for number in 1..=MOST_NAMES {
        let path = folder.join(match number {
            1 => name.to_owned(),
            number => format!("{stem} ({number}){extension}"),
        });
        match Partial::create(path, 0o666) {
            Ok((reserved, _)) => return Ok(reserved),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

/// The directory of the copies that were opened.
#[derive(Debug, Clone)]
pub(super) struct Copies {
    directory: Option<PathBuf>,
}

impl Copies {
    /// Below `cache`, or the user's cache directory (`$XDG_CACHE_HOME/my-mail`).
    pub(super) fn new(cache: Option<PathBuf>) -> Self {
        let user = || {
            let absolute = |name: &str| {
                std::env::var_os(name)
                    .map(PathBuf::from)
                    .filter(|path| path.is_absolute())
            };
            let caches = absolute("XDG_CACHE_HOME")
                .or_else(|| absolute("HOME").map(|home| home.join(".cache")))?;
            Some(caches.join("my-mail"))
        };
        Self {
            directory: cache.or_else(user).map(|cache| cache.join("opened")),
        }
    }

    /// Makes a directory for one copy.
    async fn directory(&self) -> io::Result<PathBuf> {
        let Some(all) = self.directory.clone() else {
            return Err(ErrorKind::NotFound.into());
        };
        blocking(move || {
            let mut builder = DirBuilder::new();
            builder.recursive(true).mode(0o700).create(&all)?;
            // It may be there from before, or be somebody's link: neither may let others in.
            if !fs::symlink_metadata(&all)?.is_dir() {
                return Err(ErrorKind::NotADirectory.into());
            }
            fs::set_permissions(&all, Permissions::from_mode(0o700))?;
            let one = all.join(unique());
            DirBuilder::new().mode(0o700).create(&one)?;
            Ok(one)
        })
        .await
    }

    /// Removes the copies that are at least `age` old.
    pub(super) async fn clean(&self, age: Duration) {
        let Some(all) = self.directory.clone() else {
            return;
        };
        let cleaned = blocking(move || {
            let copies = match fs::read_dir(&all) {
                Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
                copies => copies?,
            };
            for copy in copies {
                let copy = copy?;
                let modified = copy.metadata().and_then(|found| found.modified())?;
                let is_old = modified.elapsed().is_ok_and(|since| since >= age);
                if is_old || age.is_zero() {
                    remove(&copy.path())?;
                }
            }
            Ok(())
        });
        if let Err(error) = cleaned.await {
            tracing::warn!(kind = %error.kind(), "opened attachments could not be cleaned up");
        }
    }

    /// Removes these copies.
    pub(super) async fn forget(&self, copies: Vec<PathBuf>) {
        let removed = blocking(move || {
            copies
                .iter()
                .filter_map(|copy| copy.parent())
                .try_for_each(remove)
        });
        if let Err(error) = removed.await {
            tracing::warn!(kind = %error.kind(), "an opened attachment could not be removed");
        }
    }

    /// Fetches an attachment to be opened. Its copy is there until it is cleaned up.
    pub(super) async fn fetch<M: Mailbox>(
        &self,
        client: &GraphClient<M>,
        wanted: &Wanted,
        name: &SafeFileName,
        progress: impl Fn(u64, u64) + Sync,
    ) -> Result<PathBuf, FileProblem> {
        let directory = self
            .directory()
            .await
            .map_err(|error| FileProblem::from_io(&error))?;
        let path = directory.join(name.as_str());
        let got = self.fetch_to(client, wanted, path.clone(), &progress).await;
        if got.is_err() {
            // The file went with `Partial`; its directory goes too.
            let _ = blocking(move || fs::remove_dir(directory)).await;
        }
        got.map(|()| path)
    }

    async fn fetch_to<M: Mailbox>(
        &self,
        client: &GraphClient<M>,
        wanted: &Wanted,
        path: PathBuf,
        progress: &(impl Fn(u64, u64) + Sync),
    ) -> Result<(), FileProblem> {
        let partial = fetch(client, wanted, path, 0o600, progress).await?;
        let program = blocking(move || {
            let mut start = Vec::new();
            File::open(&partial.path)?
                .take(512)
                .read_to_end(&mut start)?;
            if starts_like_a_program(&start) {
                return Ok(true);
            }
            fs::set_permissions(&partial.path, Permissions::from_mode(0o400))?;
            partial.keep();
            Ok(false)
        })
        .await
        .map_err(|error| FileProblem::from_io(&error))?;
        if program {
            return Err(FileProblem::Program);
        }
        Ok(())
    }
}

/// Removes a directory with a copy, or whatever else is there; a link itself, not what it leads to.
fn remove(path: &Path) -> io::Result<()> {
    let removed = match fs::symlink_metadata(path) {
        Ok(found) if found.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) => Err(error),
    };
    match removed {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Opens a copy to hand it to the portal; `None` when it is no longer there.
pub(super) async fn open_copy(path: PathBuf) -> Option<File> {
    blocking(move || File::open(path)).await.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_known_by_name_and_by_content() {
        for name in [
            "setup.exe",
            "RUN.SH",
            "a.pdf.desktop",
            "tool.AppImage",
            "x.flatpakref",
            "x.jar",
            "script.py",
            "photo.jpg.scr",
            "a.exe.",
        ] {
            assert!(is_program(&SafeFileName::new(name)), "{name}");
        }
        for name in [
            "plan.pdf",
            "sh",
            "exe",
            "notes.sh.txt",
            "budget.xlsx",
            "photo.jpeg",
            "",
        ] {
            assert!(!is_program(&SafeFileName::new(name)), "{name}");
        }
        for start in [
            &b"\x7fELF\x02"[..],
            b"MZ\x90",
            b"#!/bin/sh",
            b"\xef\xbb\xbf#!/bin/sh",
            b"\n [Desktop Entry]\nExec=x",
            b"[Flatpak Ref]",
        ] {
            assert!(starts_like_a_program(start));
        }
        for start in [&b"%PDF-1.7"[..], b"", b"# Notes", b"  #!x", b"PK\x03\x04"] {
            assert!(!starts_like_a_program(start));
        }
    }

    #[test]
    fn a_name_that_is_taken_gets_a_number() {
        let folder = tempfile::tempdir().unwrap();
        let taken = |name: &str| {
            let reserved = reserve(folder.path(), &SafeFileName::new(name)).unwrap();
            let name = reserved
                .path
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned();
            reserved.keep();
            name
        };
        assert_eq!(taken("plan.pdf"), "plan.pdf");
        assert_eq!(taken("plan.pdf"), "plan (2).pdf");
        assert_eq!(taken("plan.pdf"), "plan (3).pdf");
        assert_eq!(taken("README"), "README");
        assert_eq!(taken("README"), "README (2)");
        // A device on Windows, and the same name as macOS and others write it.
        assert_eq!(taken("COM\u{b9}.txt"), "_COM\u{b9}.txt");
        assert_eq!(taken("caf\u{e9}.pdf"), "caf\u{e9}.pdf");
        assert_eq!(taken("cafe\u{301}.pdf"), "caf\u{e9} (2).pdf");
        drop(reserve(folder.path(), &SafeFileName::new("gone.txt")).unwrap());
        assert!(!folder.path().join("gone.txt").exists());
        let missing = reserve(&folder.path().join("none"), &SafeFileName::new("a"));
        let problem = FileProblem::from_io(&missing.err().unwrap());
        assert_eq!(problem, FileProblem::NoFolder);
    }

    #[test]
    fn errors_of_the_disk_have_their_own_words() {
        for (kind, problem) in [
            (ErrorKind::StorageFull, FileProblem::DiskFull),
            (ErrorKind::QuotaExceeded, FileProblem::DiskFull),
            (ErrorKind::PermissionDenied, FileProblem::NotAllowed),
            (ErrorKind::ReadOnlyFilesystem, FileProblem::NotAllowed),
            (ErrorKind::NotADirectory, FileProblem::NoFolder),
        ] {
            assert_eq!(FileProblem::from_io(&kind.into()), problem);
        }
        let other = FileProblem::from_io(&io::Error::other("/home/someone"));
        assert!(!format!("{other:?}").contains("someone"));
    }

    #[tokio::test]
    async fn old_copies_are_cleaned_up_and_nothing_a_link_leads_to() {
        let cache = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let precious = outside.path().join("precious");
        fs::write(&precious, "x").unwrap();
        let copies = Copies::new(Some(cache.path().to_path_buf()));
        copies.clean(Duration::ZERO).await;
        let one = copies.directory().await.unwrap();
        fs::write(one.join("a.txt"), "a").unwrap();
        let all = one.parent().unwrap();
        assert_eq!(
            fs::metadata(all).unwrap().permissions().mode() & 0o777,
            0o700
        );
        std::os::unix::fs::symlink(outside.path(), all.join("link")).unwrap();
        copies.clean(Duration::from_secs(3600)).await;
        assert!(one.exists());
        copies.clean(Duration::ZERO).await;
        assert_eq!(fs::read_dir(all).unwrap().count(), 0);
        assert!(precious.exists());
    }
}
