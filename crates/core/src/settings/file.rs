//! The settings file, `$XDG_CONFIG_HOME/my-mail/settings.json`, and the task that writes it.
//!
//! It is read once, before the core starts. A change is written a moment later, so dragging a
//! pane's edge writes once, and at the latest when the core stops. The file is replaced whole (a
//! new file, renamed over the old one), so a crash leaves the old settings or the new ones. When
//! the file is a symbolic link (a user who keeps their settings elsewhere), the file it leads to
//! is replaced and the link stays.
//!
//! Losing a setting is never a reason not to start: whatever goes wrong is logged, without the
//! path, and the settings last until the core stops.

use std::ffi::OsStr;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Map, Value};
use tokio::sync::{mpsc, oneshot};

use super::values::Settings;

/// The name of my-mail's folder in the user's configuration directory.
const DIRECTORY: &str = "my-mail";

/// The name of the file in it.
const FILE: &str = "settings.json";

/// More than any settings file holds: a file beyond this is not one.
const MAX_BYTES: u64 = 1024 * 1024;

/// How long after a change the file is written; changes meanwhile are written with it.
const SOON: Duration = Duration::from_millis(500);

/// my-mail's configuration directory, `$XDG_CONFIG_HOME/my-mail`, from this process's
/// environment, by the XDG Base Directory specification: `$HOME/.config/my-mail` when the
/// variable is unset, empty or relative. `None` when `HOME` is of no use either; the settings then
/// last until the core stops.
#[must_use]
pub fn default_settings_directory() -> Option<PathBuf> {
    directory_from(
        std::env::var_os("XDG_CONFIG_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

fn directory_from(config_home: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    let absolute = |path: &Path| path.is_absolute();
    let base = config_home
        .map(Path::new)
        .filter(|path| absolute(path))
        .map(Path::to_path_buf)
        .or_else(|| {
            home.map(Path::new)
                .filter(|path| absolute(path))
                .map(|home| home.join(".config"))
        })?;
    Some(base.join(DIRECTORY))
}

/// What the task is told.
#[derive(Debug)]
pub(super) enum Input {
    /// The settings are these now.
    Save(Settings),
    /// Write what is not written yet, then answer.
    Stop(oneshot::Sender<()>),
}

/// The file, with everything it holds.
#[derive(Debug)]
pub(super) struct SettingsFile {
    path: PathBuf,
    content: Map<String, Value>,
    /// Something is there that could not be read as settings: it is kept beside the new file.
    spoiled: bool,
}

impl SettingsFile {
    /// Reads the file in `directory`. No file, or one that cannot be read, is an empty one.
    pub(super) fn open(directory: &Path) -> Self {
        Self::at(directory.join(FILE))
    }

    fn at(path: PathBuf) -> Self {
        let (content, spoiled) = match read(&path) {
            Ok(Some(content)) => (content, false),
            Ok(None) => {
                tracing::warn!("the settings file is not one; starting with the defaults");
                (Map::new(), true)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => (Map::new(), false),
            Err(error) => {
                // Whatever is there is the user's: it is moved aside, not written over.
                tracing::warn!(kind = ?error.kind(), "the settings could not be read");
                (Map::new(), true)
            }
        };
        Self {
            path,
            content,
            spoiled,
        }
    }

    pub(super) fn settings(&self) -> Settings {
        Settings::read(&self.content)
    }

    /// Writes `settings` and everything else the file had.
    fn save(&mut self, settings: &Settings) -> io::Result<()> {
        settings.write(&mut self.content);
        let mut text = serde_json::to_vec_pretty(&self.content)?;
        text.push(b'\n');
        // The file a link leads to; the path itself when there is no file yet.
        let target = fs::canonicalize(&self.path).unwrap_or_else(|_| self.path.clone());
        let directory = target.parent().ok_or(io::ErrorKind::NotADirectory)?;
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)?;
        if self.spoiled {
            match fs::rename(&target, target.with_extension("json.old")) {
                Ok(()) => {}
                // Deleted meanwhile: there is nothing to keep any more.
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            self.spoiled = false;
        }
        // One my-mail writes at a time, so a fixed name does, and a crash leaves one at most.
        let new = target.with_extension("json.new");
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&new)?;
        file.write_all(&text)?;
        file.sync_all()?;
        fs::rename(&new, &target)
    }
}

/// The object in the file at `path`; `None` when it holds something else.
fn read(path: &Path) -> io::Result<Option<Map<String, Value>>> {
    let file = fs::File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut text = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut text)?;
    if u64::try_from(text.len()).is_ok_and(|length| length > MAX_BYTES) {
        return Ok(None);
    }
    Ok(match serde_json::from_slice(&text) {
        Ok(Value::Object(content)) => Some(content),
        _ => None,
    })
}

/// Writes the settings as they change, until it is told to stop or nobody can tell it anything.
pub(super) async fn keep(mut file: SettingsFile, mut inputs: mpsc::UnboundedReceiver<Input>) {
    let mut unsaved: Option<Settings> = None;
    loop {
        let input = if unsaved.is_some() {
            tokio::select! {
                biased;
                input = inputs.recv() => input,
                () = tokio::time::sleep(SOON) => {
                    file = write(file, unsaved.take()).await;
                    continue;
                }
            }
        } else {
            inputs.recv().await
        };
        match input {
            Some(Input::Save(settings)) => unsaved = Some(settings),
            Some(Input::Stop(reply)) => {
                write(file, unsaved).await;
                let _ = reply.send(());
                return;
            }
            None => {
                write(file, unsaved).await;
                return;
            }
        }
    }
}

/// The file as it is on the disk, after a write that panicked took what was known of it along.
async fn read_again(path: PathBuf) -> SettingsFile {
    let from = path.clone();
    match tokio::task::spawn_blocking(move || SettingsFile::at(from)).await {
        Ok(file) => file,
        // The runtime is going. Whatever is there would be moved aside, not written over.
        Err(_) => SettingsFile {
            path,
            content: Map::new(),
            spoiled: true,
        },
    }
}

/// Writes `settings`, if there are any, off the runtime's threads.
async fn write(mut file: SettingsFile, settings: Option<Settings>) -> SettingsFile {
    let Some(settings) = settings else {
        return file;
    };
    let path = file.path.clone();
    let written = tokio::task::spawn_blocking(move || {
        if let Err(error) = file.save(&settings) {
            tracing::warn!(kind = ?error.kind(), "the settings could not be written");
        }
        file
    });
    match written.await {
        Ok(file) => file,
        Err(error) => {
            tracing::error!(%error, "writing the settings failed");
            read_again(path).await
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    use serde_json::json;

    use super::*;
    use crate::settings::{Density, SettingChange};

    fn compact() -> Settings {
        Settings::default().after(SettingChange::Density(Density::Compact))
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn the_directory_follows_the_specification() {
        let from = |config: Option<&str>, home: Option<&str>| {
            directory_from(config.map(OsStr::new), home.map(OsStr::new))
        };
        let home = Some("/home/user");
        assert_eq!(from(Some("/conf"), home), Some("/conf/my-mail".into()));
        assert_eq!(from(Some("/conf"), None), Some("/conf/my-mail".into()));
        for unusable in [None, Some(""), Some("conf")] {
            let expected = Some("/home/user/.config/my-mail".into());
            assert_eq!(from(unusable, home), expected);
            assert_eq!(from(unusable, None), None);
            assert_eq!(from(unusable, Some("user")), None);
        }
    }

    #[test]
    fn no_file_is_the_defaults_and_the_first_change_makes_one() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config/my-mail");
        let mut file = SettingsFile::open(&config);
        assert_eq!(file.settings(), Settings::default());
        assert!(!config.exists(), "reading makes nothing");
        file.save(&compact()).unwrap();
        assert_eq!(SettingsFile::open(&config).settings(), compact());
        assert_eq!(mode(&config), 0o700);
        assert_eq!(mode(&config.join(FILE)), 0o600);
        assert_eq!(
            fs::read_dir(&config).unwrap().count(),
            1,
            "nothing is left over"
        );
    }

    #[test]
    fn what_another_version_wrote_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        fs::write(&path, r#"{"later": {"a": 1}, "previews": false}"#).unwrap();
        let mut file = SettingsFile::open(dir.path());
        assert!(!file.settings().previews);
        file.save(&compact()).unwrap();
        let text = fs::read(&path).unwrap();
        let written: Value = serde_json::from_slice(&text).unwrap();
        assert_eq!(written["later"], json!({"a": 1}));
        assert_eq!(written["density"], "compact");
        assert_eq!(written["previews"], true);
    }

    #[test]
    fn a_file_that_is_no_settings_file_is_kept_beside_the_new_one() {
        let long = " ".repeat(1024 * 1024 + 1);
        for text in ["{\"previews\": fal", "[1]", "", "\u{0}\u{1}", &long] {
            let dir = tempfile::tempdir().unwrap();
            fs::write(dir.path().join(FILE), text).unwrap();
            let mut file = SettingsFile::open(dir.path());
            assert_eq!(file.settings(), Settings::default());
            file.save(&compact()).unwrap();
            file.save(&compact()).unwrap();
            assert_eq!(SettingsFile::open(dir.path()).settings(), compact());
            let old = fs::read_to_string(dir.path().join("settings.json.old")).unwrap();
            assert_eq!(old, text);
        }
    }

    #[test]
    fn what_cannot_be_read_is_moved_aside_and_not_written_over() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        // Not a file at all: like one without read permission, but also for root.
        fs::create_dir(&path).unwrap();
        fs::write(path.join("inside"), "kept").unwrap();
        let mut file = SettingsFile::open(dir.path());
        assert_eq!(file.settings(), Settings::default());
        file.save(&compact()).unwrap();
        assert_eq!(SettingsFile::open(dir.path()).settings(), compact());
        let old = dir.path().join("settings.json.old/inside");
        assert_eq!(fs::read_to_string(old).unwrap(), "kept");
    }

    #[test]
    fn a_damaged_file_that_was_deleted_meanwhile_does_not_stop_saving() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        fs::write(&path, "{").unwrap();
        let mut file = SettingsFile::open(dir.path());
        fs::remove_file(&path).unwrap();
        file.save(&compact()).unwrap();
        assert_eq!(SettingsFile::open(dir.path()).settings(), compact());
    }

    #[test]
    fn a_link_stays_and_the_file_it_leads_to_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let kept = dir.path().join("dotfiles.json");
        fs::write(&kept, "{}").unwrap();
        let link = dir.path().join(FILE);
        symlink(&kept, &link).unwrap();
        SettingsFile::open(dir.path()).save(&compact()).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert!(fs::read_to_string(&kept).unwrap().contains("compact"));
    }

    #[test]
    fn a_place_that_cannot_be_used_is_an_error_and_nothing_more() {
        let dir = tempfile::tempdir().unwrap();
        // A file where the directory should be.
        let taken = dir.path().join("taken");
        fs::write(&taken, "").unwrap();
        let mut file = SettingsFile::open(&taken);
        assert_eq!(file.settings(), Settings::default());
        assert!(file.save(&compact()).is_err());
    }

    /// The task over a file in a temporary folder.
    fn task(dir: &Path) -> (mpsc::UnboundedSender<Input>, tokio::task::JoinHandle<()>) {
        let (inputs, receiver) = mpsc::unbounded_channel();
        let task = tokio::spawn(keep(SettingsFile::open(dir), receiver));
        (inputs, task)
    }

    #[tokio::test]
    async fn changes_are_written_a_moment_after_the_last_one() {
        let dir = tempfile::tempdir().unwrap();
        let (inputs, task) = task(dir.path());
        for width in 200..300 {
            let change = SettingChange::ListPaneWidth(Some(width));
            let settings = Settings::default().after(change);
            inputs.send(Input::Save(settings)).unwrap();
        }
        assert!(!dir.path().join(FILE).exists());
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        while !dir.path().join(FILE).exists() {
            assert!(tokio::time::Instant::now() < deadline, "never written");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let written = SettingsFile::open(dir.path()).settings();
        assert_eq!(written.list_pane_width, Some(299));
        drop(inputs);
        task.await.unwrap();
    }

    #[tokio::test]
    async fn stopping_writes_what_is_waiting() {
        let dir = tempfile::tempdir().unwrap();
        let (inputs, task) = task(dir.path());
        inputs.send(Input::Save(compact())).unwrap();
        let (reply, done) = oneshot::channel();
        inputs.send(Input::Stop(reply)).unwrap();
        done.await.unwrap();
        assert_eq!(SettingsFile::open(dir.path()).settings(), compact());
        task.await.unwrap();
    }

    #[tokio::test]
    async fn after_a_write_that_failed_the_file_is_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        fs::write(&path, r#"{"later": 1, "previews": false}"#).unwrap();
        let mut file = read_again(path.clone()).await;
        assert!(!file.settings().previews && !file.spoiled);
        file.save(&compact()).unwrap();
        assert!(fs::read_to_string(&path).unwrap().contains("later"));
    }

    #[tokio::test]
    async fn stopping_without_a_change_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (inputs, task) = task(dir.path());
        drop(inputs);
        task.await.unwrap();
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
