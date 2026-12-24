//! What my-mail remembers of its own runs, in its folder for that, readable by the user alone.
//!
//! - `state.json`: whether a run is under way and which drafts and messages have a window (their
//!   numbers in the database, nothing of what they say), how the last run ended, and what of the first
//!   days is done;
//! - `lock`: held while a run is under way, so that two of them do not take each other for a crash;
//! - `crash`: written by the application's signal handler, "signal seconds": the only thing that can
//!   still be done then.
//!
//! None of it is needed to run: whatever goes wrong is logged, without the path, and forgotten.

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use my_mail_model::{DraftId, MessageId, Timestamp};
use my_mail_system::folders;
use my_mail_system::ours::Kind;
use my_mail_system::private::{self, Readers};
use my_mail_system::replace;
use serde::{Deserialize, Serialize};

use super::crash_names;
use super::view::{Stopped, TaughtKey};

my_mail_system::ours! {
    /// What is in the directory.
    pub(crate) enum Remembered {
        State = "state.json", Kind::File;
        /// The state while it is written.
        NewState = "state.json.new", Kind::File;
        Lock = "lock", Kind::File;
        Crash = "crash", Kind::File;
    }
}

/// More than any of the files holds.
const MAX_BYTES: u64 = 1024 * 1024;

/// How long a start waits for a run that is just ending.
pub(super) const PATIENCE: Duration = Duration::from_secs(6);

/// How many of the taught keys are enough.
const ENOUGH: usize = 3;

/// my-mail's folder for what it remembers, where the system keeps such things ([`folders::state`]; on Linux
/// `$XDG_STATE_HOME/my-mail`). `None` when the system names no place.
#[must_use]
pub fn default_state_directory() -> Option<PathBuf> {
    folders::state()
}

/// Where the application's signal handler writes, in the state directory: the signal's number (on
/// Windows the exception's code), a space, the seconds since 1970 and a line's end.
#[must_use]
pub fn crash_file(state_directory: &Path) -> PathBuf {
    Remembered::Crash.below(state_directory)
}

/// The last run that did not end by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct LastProblem {
    /// Milliseconds since 1970.
    at: i64,
    signal: Option<i64>,
}

impl LastProblem {
    pub(super) fn at(self) -> Timestamp {
        Timestamp::from_unix_millis(self.at)
    }

    pub(super) fn signal(self) -> Option<&'static str> {
        let number = self.signal?;
        let known = crash_names::KNOWN
            .iter()
            .find(|(signal, _)| *signal == number);
        Some(known.map_or("an unknown signal", |(_, name)| *name))
    }
}

/// The state file.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
struct Content {
    /// When my-mail was first started, in milliseconds since 1970.
    first_used: Option<i64>,
    /// A run is under way, or did not end by itself.
    running: bool,
    drafts: Vec<i64>,
    messages: Vec<i64>,
    last_problem: Option<LastProblem>,
    /// A mail link has arrived, or the question about them was answered.
    mail_links_settled: bool,
    /// The taught keys that were used.
    taught: BTreeSet<String>,
    keys_learned: bool,
    /// The version whose age was told, and its months then.
    told_age: Option<(String, u32)>,
}

/// What is remembered, and the hold on it.
#[derive(Debug)]
pub(super) struct Note {
    /// `None` when nothing can be kept: without a directory, or beside another run.
    directory: Option<PathBuf>,
    /// Held as long as the note is.
    _lock: Option<File>,
    content: Content,
    /// The file has something else.
    unsaved: bool,
}

impl Note {
    /// Reads what the last run left and notes that one is under way. This waits for the disk, and up to
    /// [`PATIENCE`] for a run that is just ending.
    pub(super) fn open(directory: Option<&Path>, now: Timestamp) -> (Self, Option<Stopped>) {
        Self::open_within(directory, now, PATIENCE)
    }

    /// A note that keeps nothing.
    pub(super) fn none() -> Self {
        Self {
            directory: None,
            _lock: None,
            content: Content::default(),
            unsaved: false,
        }
    }

    fn open_within(
        directory: Option<&Path>,
        now: Timestamp,
        patience: Duration,
    ) -> (Self, Option<Stopped>) {
        let lock = directory.and_then(|directory| match lock(directory, patience) {
            Ok(lock) => lock,
            Err(error) => {
                tracing::warn!(kind = ?error.kind(), "what my-mail remembers of its runs cannot be kept");
                None
            }
        });
        let directory = directory.filter(|_| lock.is_some()).map(Path::to_path_buf);
        let mut note = Self {
            directory,
            _lock: lock,
            content: Content::default(),
            unsaved: true,
        };
        let mut stopped = None;
        if let Some(directory) = &note.directory {
            let (content, changed) = read_state(&Remembered::State.below(directory));
            note.content = content;
            let crash = take_crash(&crash_file(directory));
            if note.content.running || crash.is_some() {
                let problem = crash.unwrap_or(LastProblem {
                    at: changed.unwrap_or(now).unix_millis(),
                    signal: None,
                });
                note.content.last_problem = Some(problem);
                let drafts = std::mem::take(&mut note.content.drafts);
                let messages = std::mem::take(&mut note.content.messages);
                stopped = Some(Stopped {
                    at: problem.at(),
                    signal: problem.signal(),
                    drafts: drafts.into_iter().filter_map(DraftId::from_raw).collect(),
                    messages: messages
                        .into_iter()
                        .filter_map(MessageId::from_raw)
                        .collect(),
                });
            }
        }
        note.content.running = true;
        note.content.first_used.get_or_insert(now.unix_millis());
        note.save();
        (note, stopped)
    }

    /// Changes something, if it is another; [`Note::save`] writes it.
    fn change(&mut self, change: impl FnOnce(&mut Content)) {
        let before = self.content.clone();
        change(&mut self.content);
        self.unsaved |= self.content != before;
    }

    /// Writes what changed. This waits for the disk.
    pub(super) fn save(&mut self) {
        let Some(directory) = self.directory.as_deref().filter(|_| self.unsaved) else {
            return;
        };
        match write_state(directory, &self.content) {
            Ok(()) => self.unsaved = false,
            Err(error) => {
                tracing::warn!(kind = ?error.kind(), "what my-mail remembers of its runs could not be written");
            }
        }
    }

    pub(super) fn windows(&mut self, drafts: &[DraftId], messages: &[MessageId]) {
        self.change(|content| {
            content.drafts = drafts.iter().map(|id| id.raw()).collect();
            content.messages = messages.iter().map(|id| id.raw()).collect();
        });
    }

    /// The run ends by itself.
    pub(super) fn end(&mut self) {
        self.change(|content| {
            content.running = false;
            content.drafts.clear();
            content.messages.clear();
        });
    }

    /// When my-mail was first used.
    pub(super) fn first_used(&self) -> Option<Timestamp> {
        self.content.first_used.map(Timestamp::from_unix_millis)
    }

    pub(super) fn last_problem(&self) -> Option<LastProblem> {
        self.content.last_problem
    }

    pub(super) fn mail_links_settled(&self) -> bool {
        self.content.mail_links_settled
    }

    pub(super) fn settle_mail_links(&mut self) {
        self.change(|content| content.mail_links_settled = true);
    }

    /// Whether it is news that `version` is `months` old: it is told once for each month.
    pub(super) fn tells_age(&mut self, version: &str, months: u32) -> bool {
        let told = self.content.told_age.as_ref();
        let news = told.is_none_or(|(told, then)| told != version || *then < months);
        if news {
            self.change(|content| content.told_age = Some((version.to_owned(), months)));
        }
        news
    }

    pub(super) fn teaches_keys(&self) -> bool {
        !self.content.keys_learned
    }

    /// A taught key was used; true when that was enough.
    pub(super) fn used(&mut self, key: TaughtKey) -> bool {
        if self.content.keys_learned {
            return false;
        }
        self.change(|content| {
            content.taught.insert(key.as_str().to_owned());
        });
        self.content.taught.len() >= ENOUGH && self.keys_learned()
    }

    /// The lesson is over; true when it was not before.
    pub(super) fn keys_learned(&mut self) -> bool {
        let was = self.content.keys_learned;
        self.change(|content| content.keys_learned = true);
        !was
    }
}

/// Takes the lock; `None` when another run keeps it.
pub(super) fn lock(directory: &Path, patience: Duration) -> io::Result<Option<File>> {
    private::create_folder(directory)?;
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(false);
    let file = private::open(
        &Remembered::Lock.below(directory),
        &mut options,
        Readers::User,
    )?;
    let until = Instant::now() + patience;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(TryLockError::Error(error)) => return Err(error),
            Err(TryLockError::WouldBlock) if Instant::now() >= until => {
                tracing::info!("another my-mail runs; this one remembers nothing of its own run");
                return Ok(None);
            }
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

fn read(path: &Path) -> io::Result<(Vec<u8>, Option<Timestamp>)> {
    // Not a pipe or a device somebody put there, which would never end.
    let file = File::open(path)?;
    let about = file.metadata()?;
    if !about.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let changed = about.modified().ok().and_then(|at| {
        let since = at.duration_since(std::time::UNIX_EPOCH).ok()?;
        i64::try_from(since.as_millis()).ok()
    });
    let mut bytes = Vec::new();
    file.take(MAX_BYTES).read_to_end(&mut bytes)?;
    Ok((bytes, changed.map(Timestamp::from_unix_millis)))
}

/// The state and when it was written; the defaults when there is none to read.
fn read_state(path: &Path) -> (Content, Option<Timestamp>) {
    match read(path) {
        Ok((bytes, changed)) => {
            if let Ok(content) = serde_json::from_slice(&bytes) {
                (content, changed)
            } else {
                tracing::warn!("what my-mail remembered of its runs cannot be read");
                (Content::default(), None)
            }
        }
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                tracing::warn!(kind = ?error.kind(), "what my-mail remembered of its runs cannot be read");
            }
            (Content::default(), None)
        }
    }
}

/// What the signal handler wrote, which is removed.
fn take_crash(path: &Path) -> Option<LastProblem> {
    let (bytes, changed) = read(path).ok()?;
    // One that stays would be told at every start.
    if let Err(error) = replace::while_held(path, || fs::remove_file(path)) {
        tracing::warn!(kind = ?error.kind(), "the note of a crash could not be removed");
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut words = text.split_whitespace();
    let signal = words.next().and_then(|word| word.parse().ok());
    let seconds: Option<i64> = words.next().and_then(|word| word.parse().ok());
    let at = seconds
        .and_then(|seconds| seconds.checked_mul(1000))
        .or_else(|| changed.map(Timestamp::unix_millis))?;
    Some(LastProblem { at, signal })
}

/// Replaces the file whole, so that a crash leaves the old one or the new one.
fn write_state(directory: &Path, content: &Content) -> io::Result<()> {
    let new = Remembered::NewState.below(directory);
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    // One of an earlier time may still be there, and held by a virus scanner.
    let mut file = replace::while_held(&new, || private::open(&new, &mut options, Readers::User))?;
    file.write_all(&serde_json::to_vec_pretty(content)?)?;
    file.sync_all()?;
    replace::rename(&new, &Remembered::State.below(directory))
}

#[cfg(test)]
mod tests {

    use super::*;

    fn moment(millis: i64) -> Timestamp {
        Timestamp::from_unix_millis(millis)
    }

    fn open(directory: &Path) -> (Note, Option<Stopped>) {
        Note::open_within(Some(directory), moment(5_000), Duration::from_millis(50))
    }

    fn ids() -> (DraftId, MessageId) {
        (
            DraftId::from_raw(3).unwrap(),
            MessageId::from_raw(8).unwrap(),
        )
    }

    #[cfg(windows)]
    #[test]
    fn a_file_left_over_that_a_scanner_holds_is_waited_for() {
        let dir = tempfile::tempdir().unwrap();
        let held = crate::test_files::held_for_a_moment(&Remembered::NewState.below(dir.path()));
        let content = Content {
            keys_learned: true,
            ..Content::default()
        };
        write_state(dir.path(), &content).unwrap();
        held.join().unwrap();
        assert!(
            read_state(&Remembered::State.below(dir.path()))
                .0
                .keys_learned
        );
    }

    #[test]
    fn a_run_that_ends_by_itself_leaves_nothing_to_say() {
        let dir = tempfile::tempdir().unwrap();
        let place = dir.path().join("state");
        let (mut note, stopped) = open(&place);
        assert_eq!(stopped, None);
        let (draft, message) = ids();
        note.windows(&[draft], &[message]);
        note.save();
        note.end();
        note.save();
        drop(note);
        let (note, stopped) = open(&place);
        assert_eq!((stopped, note.last_problem()), (None, None));
        assert_eq!(note.first_used(), Some(moment(5_000)));
        crate::test_files::assert_mode(&place, 0o700);
        crate::test_files::assert_mode(&Remembered::State.below(&place), 0o600);
    }

    #[test]
    fn a_crash_brings_back_what_was_open_once() {
        let dir = tempfile::tempdir().unwrap();
        let (mut note, _) = open(dir.path());
        let (draft, message) = ids();
        note.windows(&[draft], &[message]);
        note.save();
        drop(note);
        let (number, name) = crash_names::KNOWN[0];
        fs::write(crash_file(dir.path()), format!("{number} 1766000000\n")).unwrap();
        let (note, stopped) = open(dir.path());
        let expected = Stopped {
            at: moment(1_766_000_000_000),
            signal: Some(name),
            drafts: vec![draft],
            messages: vec![message],
        };
        assert_eq!(stopped, Some(expected));
        assert!(!crash_file(dir.path()).exists());
        drop(note);
        // The next one: this run did not end by itself either, and nothing was open.
        let (mut note, stopped) = open(dir.path());
        let stopped = stopped.unwrap();
        assert_eq!((stopped.signal, stopped.drafts.len()), (None, 0));
        note.end();
        note.save();
        drop(note);
        let (note, stopped) = open(dir.path());
        assert_eq!(stopped, None);
        assert!(note.last_problem().is_some(), "for the details");
    }

    #[test]
    fn a_crash_note_that_makes_no_sense_is_still_a_crash() {
        for (text, signal) in [
            ("", None),
            ("x y", None),
            ("99 1", Some("an unknown signal")),
        ] {
            let dir = tempfile::tempdir().unwrap();
            fs::write(crash_file(dir.path()), text).unwrap();
            let (_, stopped) = open(dir.path());
            assert_eq!(stopped.unwrap().signal, signal, "{text}");
        }
    }

    #[test]
    fn a_second_run_beside_the_first_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (mut first, _) = open(dir.path());
        first.windows(&[ids().0], &[]);
        first.save();
        let (mut second, stopped) = open(dir.path());
        assert_eq!(stopped, None);
        second.end();
        second.save();
        drop((first, second));
        assert_eq!(open(dir.path()).1.unwrap().drafts, [ids().0]);
    }

    #[test]
    fn a_start_waits_for_a_run_that_is_ending() {
        let dir = tempfile::tempdir().unwrap();
        let (mut first, _) = open(dir.path());
        let ending = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            first.end();
            first.save();
        });
        let (_, stopped) = Note::open_within(Some(dir.path()), moment(1), Duration::from_secs(20));
        assert_eq!(stopped, None);
        ending.join().unwrap();
    }

    #[test]
    fn what_cannot_be_read_or_written_stops_nothing() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(Remembered::State.below(dir.path()), "{ no").unwrap();
        assert_eq!(open(dir.path()).1, None);
        let file = dir.path().join("file");
        fs::write(&file, "").unwrap();
        for place in [Some(file.as_path()), None] {
            let (mut note, stopped) = Note::open_within(place, moment(1), Duration::ZERO);
            assert_eq!(stopped, None);
            note.settle_mail_links();
            note.save();
            assert!(note.mail_links_settled());
        }
    }

    #[test]
    fn three_keys_or_got_it_end_the_lesson_once() {
        let dir = tempfile::tempdir().unwrap();
        let (mut note, _) = open(dir.path());
        assert!(!note.used(TaughtKey::Move) && !note.used(TaughtKey::Move));
        assert!(!note.used(TaughtKey::Search) && note.teaches_keys());
        note.save();
        drop(note);
        let (mut note, _) = open(dir.path());
        assert!(note.used(TaughtKey::Reply));
        assert!(!note.used(TaughtKey::Archive) && !note.keys_learned());
        assert!(!note.teaches_keys());
        let (mut other, _) = Note::open(None, moment(1));
        assert!(other.keys_learned() && !other.teaches_keys());
    }
}
