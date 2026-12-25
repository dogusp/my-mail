//! Attachments, and whole messages, on their way to the user: saved where the user chose, or opened from a private copy.
//!
//! - A file is written beside its place under a name of its own and moved there once it is whole, so
//!   what is at the user's path is never half a file. What is left of one that failed or was stopped goes.
//! - A file to be opened is a copy in a directory only the user can enter, under a safe name and
//!   without permission to run or to write it: what is changed in the application is saved
//!   elsewhere, as with any mail client. The copies go at the next start, a day later, or with their
//!   account.
//! - Both are marked as from the internet, where the system has such a mark.
//! - A program is never opened, by its name or by what it is: the first bytes are looked at too.

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::{StreamExt as _, TryStreamExt as _, stream};
use my_mail_model::{SafeFileName, ServerId};
use my_mail_provider::{Client, DownloadError, DownloadProgress};
use my_mail_system::folders;
use my_mail_system::private::{self, Readers};
use my_mail_system::replace;
use tokio::io::AsyncWriteExt as _;

use super::view::{FileProblem, FileState, Problem};
use crate::accounts::portal::BrowserError;
use crate::mail::Mailbox;

/// The extensions of what does something when it is opened, on any system, as a file may be carried from one to
/// another: programs, scripts, installers, disk images, settings, and links that start a program.
///
/// From three lists, all looked at in December 2026: what Outlook blocks (Microsoft, "Blocked attachments in
/// Outlook", every entry); what Firefox never opens from a download or knows as a script, an installer, a disk
/// image or settings (`ApplicationReputation.cpp`, where the Mac's are marked; Apple gives out no list of the
/// types macOS calls unsafe); and what Linux runs. `rdp`, `wsl` and `cjs` are ours: a connection to somebody's
/// computer, a Linux for Windows, a script. A file with one of these is saved, not opened.
#[rustfmt::skip]
const PROGRAMS: &[&str] = &[
    "action", "ad", "ade", "adp", "afploc", "air", "apk", "app", "appcontent-ms", "appimage",
    "appinstaller", "applescript", "application", "appref-ms", "appx", "appxbundle", "asp", "aspx",
    "asx", "atloc", "bas", "bash", "bat", "bgi", "bin", "cab", "caction", "cdr", "cdxml", "cer",
    "chm", "cjs", "class", "cmd", "cnt", "com", "command", "configprofile", "cpi", "cpl", "crt",
    "crx", "csh", "dart", "dc42", "deb", "definition", "der", "deskthemepack", "desktop", "dex",
    "dhtm", "dhtml", "diagcab", "diskcopy42", "dll", "dmg", "dmgpart", "drv", "dvdr", "dylib",
    "efi", "elf", "exe", "fileloc", "fish", "flatpak", "flatpakref", "flatpakrepo", "ftploc", "fxp",
    "gadget", "grp", "hfs", "hlp", "hpj", "hta", "htc", "htt", "img", "imgpart", "inetloc", "inf",
    "ins", "internetconnect", "iso", "isp", "its", "jar", "jnlp", "job", "js", "jse", "kext", "ksh",
    "library-ms", "lnk", "lua", "mad", "maf", "mag", "mam", "maq", "mar", "mas", "mat", "mau",
    "mav", "maw", "mcf", "mda", "mdb", "mde", "mdt", "mdw", "mdz", "mht", "mhtml", "mjs",
    "mobileconfig", "mof", "mpkg", "msc", "msh", "msh1", "msh1xml", "msh2", "msh2xml", "mshxml",
    "msi", "msix", "msixbundle", "msp", "mst", "msu", "ndif", "networkconnect", "ocx", "ops",
    "osas", "osax", "osd", "oxt", "pcd", "pet", "php", "pif", "pkg", "pl", "plg", "prefpane", "prf",
    "prg", "printerexport", "ps1", "ps1xml", "ps2", "ps2xml", "psc1", "psc2", "psd1", "psdm1",
    "psm1", "pssc", "pst", "pup", "py", "pyc", "pyd", "pyo", "pyw", "pyz", "pyzw", "qlgenerator",
    "rb", "rdp", "reg", "rpm", "run", "saver", "scf", "scpt", "scptd", "scr", "sct", "search-ms",
    "searchconnector-ms", "seplugin", "service", "settingcontent-ms", "sh", "shar", "shb", "shs",
    "slp", "smi", "snap", "so", "sparsebundle", "sparseimage", "swm", "sys", "tcl", "tcsh",
    "terminal", "theme", "themepack", "tmp", "tool", "udif", "udl", "url", "vb", "vbe", "vbp",
    "vbs", "vbscript", "vhd", "vhdx", "vmdk", "vsmacros", "vsw", "webloc", "webpnp", "website",
    "wflow", "wim", "workflow", "ws", "wsb", "wsc", "wsf", "wsh", "wsl", "xbap", "xip", "xll",
    "xnk", "xpi", "xrm-ms", "zsh",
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

/// The host an address leads to, as the internet writes it. `None` for one that has none.
pub(crate) fn host_of(address: &str) -> Option<String> {
    let address = url::Url::parse(address).ok()?;
    address.host_str().map(str::to_owned)
}

/// Whether a file called `name` is a program.
pub(crate) fn is_program(name: &SafeFileName) -> bool {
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
    /// Why a file of the user's could not be written.
    pub(crate) fn from_io(error: &io::Error) -> Self {
        match error.kind() {
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Self::DiskFull,
            ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => Self::NotAllowed,
            ErrorKind::NotFound | ErrorKind::NotADirectory => Self::NoFolder,
            ErrorKind::FileTooLarge => Self::TooLarge,
            // The error of the system alone: with a path it would name the user's folders.
            kind => Self::Write(kind.to_string()),
        }
    }

    pub(crate) fn from_download(error: &DownloadError) -> Self {
        match error {
            DownloadError::Provider(error) => Self::Fetch(Problem::from_provider(error)),
            DownloadError::TooLarge { .. } => Self::TooLarge,
            DownloadError::Write(error) => Self::from_io(error),
        }
    }
}

/// Something that can be fetched into a file: an attachment, a message, a file of an event.
pub(crate) trait Source: Sync {
    /// About how many bytes it has.
    fn size(&self) -> u64;

    /// Its bytes are on this computer already: there is nothing to wait for.
    fn is_here(&self) -> bool {
        false
    }

    /// Writes all of it to `file`, and says how far it is. What is there when this fails is thrown away.
    fn write_to(
        &self,
        file: &mut tokio::fs::File,
        progress: impl FnMut(DownloadProgress) + Send,
    ) -> impl Future<Output = Result<(), FileProblem>> + Send;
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

/// What is wanted of a mail, and who is asked for it.
struct OfMail<'a, M> {
    client: Option<&'a Client<M>>,
    wanted: &'a Wanted,
}

impl<M: Mailbox> Source for OfMail<'_, M> {
    fn size(&self) -> u64 {
        self.wanted.size
    }

    fn is_here(&self) -> bool {
        self.wanted.kept.is_some()
    }

    async fn write_to(
        &self,
        file: &mut tokio::fs::File,
        progress: impl FnMut(DownloadProgress) + Send,
    ) -> Result<(), FileProblem> {
        let wanted = self.wanted;
        if let Some(kept) = &wanted.kept {
            let written = file.write_all(kept).await;
            return written.map_err(|error| FileProblem::from_io(&error));
        }
        let client = self
            .client
            .ok_or_else(|| FileProblem::Fetch(Problem::not_found()))?;
        let limit = match &wanted.attachment {
            Some(_) => most_bytes(wanted.size),
            None => MAX_MESSAGE_BYTES,
        };
        let attachment = wanted.attachment.as_ref();
        let done = client.download(&wanted.message, attachment, file, limit, progress);
        done.await
            .map(|_| ())
            .map_err(|error| FileProblem::from_download(&error))
    }
}

/// A file that goes with its owner unless it was kept.
struct Partial {
    path: PathBuf,
    kept: bool,
}

impl Partial {
    fn create(path: PathBuf, readers: Readers) -> io::Result<(Self, File)> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        let file = private::open(&path, &mut options, readers)?;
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

/// Fetches `source` into a new file at `path`, whole and on the disk when this returns.
async fn fetch(
    source: &impl Source,
    path: PathBuf,
    readers: Readers,
    progress: &(impl Fn(u64, u64) + Sync),
) -> Result<Partial, FileProblem> {
    let (partial, file) = blocking(move || Partial::create(path, readers))
        .await
        .map_err(|error| FileProblem::from_io(&error))?;
    let mut file = tokio::fs::File::from_std(file);
    let size = source.size();
    let mut told = tokio::time::Instant::now();
    if !source.is_here() {
        progress(0, size);
    }
    let tell = |now: DownloadProgress| {
        if told.elapsed() >= PROGRESS_EVERY {
            told = tokio::time::Instant::now();
            let total = now.total.unwrap_or(size);
            progress(now.received, total.max(now.received));
        }
    };
    source.write_to(&mut file, tell).await?;
    settle(&mut file)
        .await
        .map_err(|error| FileProblem::from_io(&error))?;
    Ok(partial)
}

/// All of it is on the disk.
async fn settle(file: &mut tokio::fs::File) -> io::Result<()> {
    file.flush().await?;
    file.sync_all().await
}

/// The most bytes that are taken for an attachment that is said to have `size`.
pub(crate) const fn most_bytes(size: u64) -> u64 {
    size.saturating_mul(3).saturating_add(MARGIN)
}

/// Where a file is saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Place {
    /// At this path, in place of what is there: the user was asked.
    At(PathBuf),
    /// In this folder under this name, or the next that is free.
    In(PathBuf, SafeFileName),
}

/// Saves an attachment and says where.
pub(super) async fn save<M: Mailbox>(
    client: Option<&Client<M>>,
    wanted: &Wanted,
    place: Place,
    progress: impl Fn(u64, u64) + Sync,
) -> Result<PathBuf, FileProblem> {
    save_from(&OfMail { client, wanted }, place, progress).await
}

/// Saves something and says where.
pub(crate) async fn save_from(
    source: &impl Source,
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
    // The user's own file: who may read it is as with all of them.
    let partial = fetch(source, beside, Readers::AsUsual, &progress).await?;
    let target = to.clone();
    blocking(move || {
        private::mark_from_the_internet(&partial.path);
        replace::rename(&partial.path, &target)?;
        partial.keep();
        if let Some(reserved) = reserved {
            reserved.keep();
        }
        // The name is on the disk with its folder.
        private::flush_folder(&folder)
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
        match Partial::create(path, Readers::AsUsual) {
            Ok((reserved, _)) => return Ok(reserved),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

/// So many messages are fetched at the same time.
const AT_ONCE: usize = 4;

/// The directory of the copies that were opened.
#[derive(Debug, Clone)]
pub(crate) struct Copies {
    directory: Option<PathBuf>,
}

impl Copies {
    /// Below `cache`, or my-mail's own folder for what can go ([`folders::cache`]).
    pub(crate) fn new(cache: Option<PathBuf>) -> Self {
        let cache = cache.or_else(folders::cache);
        Self {
            directory: cache.map(|cache| cache.join("opened")),
        }
    }

    /// Whether a file is one of them. Blocks.
    pub(crate) fn has(&self, file: &Path) -> bool {
        let Some(all) = &self.directory else {
            return false;
        };
        // Whatever links lead there.
        let real = |path: &Path| fs::canonicalize(path).ok();
        real(file)
            .zip(real(all))
            .is_some_and(|(file, all)| file.starts_with(all))
    }

    /// Makes a directory for one copy.
    async fn directory(&self) -> io::Result<PathBuf> {
        let Some(all) = self.directory.clone() else {
            return Err(ErrorKind::NotFound.into());
        };
        blocking(move || {
            private::create_folder(&all)?;
            // It may be there from before, or be somebody's link: neither may let others in.
            if !fs::symlink_metadata(&all)?.is_dir() {
                return Err(ErrorKind::NotADirectory.into());
            }
            private::close_folder(&all)?;
            let one = all.join(unique());
            private::create_new_folder(&one)?;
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
    pub(crate) async fn forget(&self, copies: Vec<PathBuf>) {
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

    /// Fetches whole messages under these names, a few at a time: every one of them, or none. The copies are what a file manager
    /// copies from, so they can be written to as any file of the user's.
    pub(super) async fn fetch_messages<M: Mailbox>(
        &self,
        messages: Vec<(Option<Client<M>>, Wanted, String)>,
    ) -> Result<Vec<PathBuf>, FileProblem> {
        let directory = self
            .directory()
            .await
            .map_err(|error| FileProblem::from_io(&error))?;
        let guard = Unfinished(Some(directory.clone()));
        let fetched = messages.into_iter().map(|(client, wanted, name)| {
            let path = directory.join(name);
            async move {
                let source = OfMail {
                    client: client.as_ref(),
                    wanted: &wanted,
                };
                let partial = fetch(&source, path, Readers::User, &|_, _| {}).await?;
                private::mark_from_the_internet(&partial.path);
                let path = partial.path.clone();
                partial.keep();
                Ok(path)
            }
        });
        let paths = stream::iter(fetched)
            .buffered(AT_ONCE)
            .try_collect()
            .await?;
        guard.finished();
        Ok(paths)
    }

    /// Fetches an attachment to be opened. Its copy is there until it is cleaned up.
    pub(super) async fn fetch<M: Mailbox>(
        &self,
        client: Option<&Client<M>>,
        wanted: &Wanted,
        name: &SafeFileName,
        progress: impl Fn(u64, u64) + Sync,
    ) -> Result<PathBuf, FileProblem> {
        self.fetch_from(&OfMail { client, wanted }, name, progress)
            .await
    }

    /// Fetches something to be opened. Its copy is there until it is cleaned up.
    pub(crate) async fn fetch_from(
        &self,
        source: &impl Source,
        name: &SafeFileName,
        progress: impl Fn(u64, u64) + Sync,
    ) -> Result<PathBuf, FileProblem> {
        let directory = self
            .directory()
            .await
            .map_err(|error| FileProblem::from_io(&error))?;
        let path = directory.join(name.as_str());
        let got = fetch_to(source, path.clone(), &progress).await;
        if got.is_err() {
            // The file went with `Partial`; its directory goes too.
            let _ = blocking(move || fs::remove_dir(directory)).await;
        }
        got.map(|()| path)
    }
}

/// Fetches a copy that will be opened. One that is a program goes again.
async fn fetch_to(
    source: &impl Source,
    path: PathBuf,
    progress: &(impl Fn(u64, u64) + Sync),
) -> Result<(), FileProblem> {
    let partial = fetch(source, path, Readers::User, progress).await?;
    let program = blocking(move || {
        let mut start = Vec::new();
        File::open(&partial.path)?
            .take(512)
            .read_to_end(&mut start)?;
        if starts_like_a_program(&start) {
            return Ok(true);
        }
        private::mark_from_the_internet(&partial.path);
        private::read_only(&partial.path)?;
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

/// The directory of copies that are still fetched: it goes with them when that ends early.
struct Unfinished(Option<PathBuf>);

impl Unfinished {
    fn finished(mut self) {
        self.0 = None;
    }
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        if let Some(directory) = self.0.take()
            && let Err(error) = remove(&directory)
            && error.kind() != ErrorKind::NotFound
        {
            tracing::warn!(kind = %error.kind(), "copies of messages could not be removed");
        }
    }
}

/// Removes a directory with a copy, or whatever else is there; a link itself, not what it leads to.
fn remove(path: &Path) -> io::Result<()> {
    let removed = match fs::symlink_metadata(path) {
        Ok(found) if found.is_dir() => fs::remove_dir_all(path),
        // Windows takes a link to a folder away as a folder.
        Ok(found) if found.is_symlink() => {
            fs::remove_file(path).or_else(|error| fs::remove_dir(path).map_err(|_| error))
        }
        Ok(_) => fs::remove_file(path),
        Err(error) => Err(error),
    };
    match removed {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Opens a copy to hand it to the portal; `None` when it is no longer there.
pub(crate) async fn open_copy(path: PathBuf) -> Option<File> {
    blocking(move || File::open(path)).await.ok()
}

/// What came of handing something to the user's desktop.
pub(crate) fn opened(result: Result<(), BrowserError>) -> Result<FileState, FileProblem> {
    match result {
        Ok(()) => Ok(FileState::Opened),
        // The user closed the question which application to use.
        Err(BrowserError::Refused(1)) => Ok(FileState::Cancelled),
        Err(error) => {
            tracing::warn!(kind = error.kind(), "an attachment could not be opened");
            Err(FileProblem::NoApplication)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_files::{assert_mode, link_folder};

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
    fn every_kind_of_program_is_known_however_it_is_written() {
        assert!(PROGRAMS.is_sorted(), "one is found when they are sorted");
        // Those that were missing once.
        for kind in [
            "msc",
            "chm",
            "xll",
            "appinstaller",
            "settingcontent-ms",
            "terminal",
            "inetloc",
        ] {
            assert!(PROGRAMS.contains(&kind), "{kind}");
        }
        for kind in PROGRAMS {
            assert_eq!(*kind, kind.to_ascii_lowercase());
            let mixed: String = kind
                .char_indices()
                .map(|(at, c)| {
                    if at % 2 == 0 {
                        c.to_ascii_uppercase()
                    } else {
                        c
                    }
                })
                .collect();
            for name in [
                format!("a.{kind}"),
                format!("a.{}", kind.to_uppercase()),
                format!("a.{mixed}"),
                format!("invoice.pdf.{kind}"),
                format!("a.{kind}."),
                format!("a.{kind} . ."),
                format!("a.{kind}\u{a0}"),
                // Longer than a name may be: it is cut before its extension.
                format!("{}.{kind}", "a".repeat(500)),
                format!("{}.pdf.{kind}", "\u{e9} ".repeat(150)),
                // Drawn from right to left it would end in another extension.
                format!("a\u{202e}fdp.{kind}"),
                format!("a.\u{200f}{kind}\u{200e}"),
                format!("a.{kind}\u{2069}"),
            ] {
                assert!(is_program(&SafeFileName::new(&name)), "{name:?}");
            }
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
        assert_mode(all, 0o700);
        link_folder(outside.path(), &all.join("link")).unwrap();
        copies.clean(Duration::from_secs(3600)).await;
        assert!(one.exists());
        copies.clean(Duration::ZERO).await;
        assert_eq!(fs::read_dir(all).unwrap().count(), 0);
        assert!(precious.exists());
    }
}
