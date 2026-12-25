//! The files of an event ([`FormFile`]): those it has, those that are being copied for it, and what is to become of them when the event is
//! sent.
//!
//! What the user attaches is **copied at once**, beside the database: what they chose can be moved or changed before the event goes out. Until
//! the copy is there the event is not sent. A copy that was cut off, by the end of my-mail for one, is not begun again by itself: only the name
//! of the file is kept, and the user is told.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

use my_mail_model::{EventFile, FileAt, FilesWish, NewEventFile, RemoteId, SafeFileName, SeenFile};
use serde::{Deserialize, Serialize};

use crate::ParentWindow;
use crate::writing::{FileFault, FileProgress};

/// A file in the form of an event. `Debug` does not show its name.
#[derive(Clone, PartialEq, Eq)]
pub struct FormFile {
    /// Its number, for [`FormAct::Detach`](super::FormAct::Detach). No other file has it as long as my-mail runs.
    pub id: i64,
    /// Its name.
    pub name: SafeFileName,
    /// Its size in bytes; `None` where nobody says.
    pub size: Option<u64>,
    /// How it stands: [`Ready`](FileProgress::Ready) is one the event has, or that is copied; while it is copied it is
    /// [`Uploading`](FileProgress::Uploading).
    pub progress: FileProgress,
}

impl fmt::Debug for FormFile {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FormFile")
            .field("id", &self.id)
            .field("size", &self.size)
            .field("progress", &self.progress)
            .finish_non_exhaustive()
    }
}

/// Whether a file does something when it is opened, by its name: it is never opened, only saved.
#[must_use]
pub fn is_program(file: &EventFile) -> bool {
    crate::reading::files::is_program(&file.name)
}

/// Where a file leads that is only a link: the host of its address, as the internet writes it (`xn--…` where it is not ASCII), so that no
/// letter looks like another. The file's name is a stranger's and says nothing of that.
#[must_use]
pub fn link_host(file: &EventFile) -> Option<String> {
    match &file.at {
        FileAt::Link(address) => crate::reading::files::host_of(address),
        FileAt::There | FileAt::Elsewhere => None,
    }
}

/// What the user does with the files of an event that is looked at.
#[derive(Clone, PartialEq, Eq)]
pub enum FileAct {
    /// Say which they are: [`CalendarEvent::Files`](super::CalendarEvent::Files) comes once that is known, and again whenever they are others,
    /// until something else is looked at.
    List,
    /// Open one with the user's application for it; one that is a link in the browser. A program is never opened.
    Open {
        /// Which.
        file: RemoteId,
        /// The window over which the desktop may ask something.
        window: ParentWindow,
    },
    /// Save one.
    Save {
        /// Which.
        file: RemoteId,
        /// Here, in place of what is there: the user was asked.
        to: PathBuf,
    },
}

impl fmt::Debug for FileAct {
    /// Without the path.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::List => "List",
            Self::Open { .. } => "Open",
            Self::Save { .. } => "Save",
        })
    }
}

/// What was done to the files of an event while it was written, as it is stored with everything else.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct FileWork {
    /// They come to it, and are copied.
    pub(super) added: Vec<NewEventFile>,
    /// They go from it.
    pub(super) removed: Vec<RemoteId>,
    /// How those stood among the event's files.
    #[serde(default)]
    pub(super) known: Vec<SeenFile>,
    /// The names of those that were chosen and are not copied.
    pub(super) unfinished: Vec<String>,
}

impl FileWork {
    pub(super) const fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.unfinished.is_empty()
    }

    /// What is asked of the event's server.
    pub(super) fn wish(&self) -> Option<FilesWish> {
        let wish = FilesWish {
            add: self.added.clone(),
            remove: self.removed.clone(),
            seen_at: None,
            known: self.known.clone(),
        };
        (!wish.is_empty()).then_some(wish)
    }
}

/// The files that stand in a form.
#[derive(Clone, Default)]
pub(super) struct Tray {
    rows: Vec<Row>,
    removed: Vec<RemoteId>,
    /// How those stood among the event's files when it was read last.
    known: Vec<SeenFile>,
    /// All the event had then, also what the user took out.
    had: Vec<EventFile>,
}

#[derive(Clone)]
struct Row {
    id: i64,
    is: Is,
}

#[derive(Clone)]
enum Is {
    /// The event has it.
    There(EventFile),
    /// It is copied, and goes to the event when that is sent.
    Copied(NewEventFile),
    /// It is being copied, or could not be.
    Chosen(Chosen),
    /// It was chosen once, and never copied to its end. Where it was nobody knows any more.
    CutOff(SafeFileName),
}

#[derive(Clone)]
struct Chosen {
    name: SafeFileName,
    from: PathBuf,
    size: u64,
    progress: FileProgress,
    /// Whoever copies it stops when this says so.
    goes_on: Arc<AtomicBool>,
}

/// A file that is to be copied.
pub(super) struct ToCopy {
    pub(super) id: i64,
    pub(super) from: PathBuf,
    pub(super) goes_on: Arc<AtomicBool>,
}

/// A number no other file had since my-mail was started: an answer about one that is gone meets no other.
fn number() -> i64 {
    static NEXT: AtomicI64 = AtomicI64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl Row {
    fn new(is: Is) -> Self {
        Self { id: number(), is }
    }

    fn shown(&self) -> FormFile {
        let ready = |name, size| FormFile {
            id: self.id,
            name,
            size,
            progress: FileProgress::Ready,
        };
        match &self.is {
            Is::There(file) => ready(file.name.clone(), file.size),
            Is::Copied(file) => ready(SafeFileName::new(&file.name), Some(file.size)),
            Is::Chosen(file) => FormFile {
                progress: file.progress.clone(),
                ..ready(file.name.clone(), Some(file.size))
            },
            Is::CutOff(name) => FormFile {
                progress: FileProgress::Failed(FileFault::CutOff),
                ..ready(name.clone(), None)
            },
        }
    }
}

impl Tray {
    /// The files of something that was written before. Those the event has come later ([`Self::has`]).
    pub(super) fn of(work: &FileWork) -> Self {
        let copied = work.added.iter().cloned().map(Is::Copied);
        let cut_off = work.unfinished.iter();
        let cut_off = cut_off.map(|name| Is::CutOff(SafeFileName::new(name)));
        Self {
            rows: copied.chain(cut_off).map(Row::new).collect(),
            removed: work.removed.clone(),
            known: work.known.clone(),
            had: Vec::new(),
        }
    }

    pub(super) fn work(&self) -> FileWork {
        let mut work = FileWork {
            removed: self.removed.clone(),
            known: self.known.clone(),
            ..FileWork::default()
        };
        for row in &self.rows {
            match &row.is {
                Is::There(_) => {}
                Is::Copied(file) => work.added.push(file.clone()),
                Is::Chosen(Chosen { name, .. }) | Is::CutOff(name) => {
                    work.unfinished.push(name.as_str().to_owned());
                }
            }
        }
        work
    }

    pub(super) fn shown(&self) -> Vec<FormFile> {
        self.rows.iter().map(Row::shown).collect()
    }

    /// The user chose a file. It has to be copied.
    pub(super) fn chooses(&mut self, from: PathBuf) -> ToCopy {
        let goes_on = Arc::new(AtomicBool::new(true));
        let name = from.file_name().unwrap_or_default().to_string_lossy();
        let row = Row::new(Is::Chosen(Chosen {
            name: SafeFileName::new(&name),
            from: from.clone(),
            size: 0,
            progress: FileProgress::Waiting,
            goes_on: Arc::clone(&goes_on),
        }));
        let id = row.id;
        self.rows.push(row);
        ToCopy { id, from, goes_on }
    }

    fn chosen(&mut self, id: i64) -> Option<&mut Chosen> {
        self.rows.iter_mut().find_map(|row| match &mut row.is {
            Is::Chosen(file) if row.id == id => Some(file),
            _ => None,
        })
    }

    /// One that could not be copied is tried once more. `None` when there is nothing to try.
    pub(super) fn tries_again(&mut self, id: i64) -> Option<ToCopy> {
        let file = self.chosen(id)?;
        if !matches!(file.progress, FileProgress::Failed(_)) {
            return None;
        }
        file.progress = FileProgress::Waiting;
        file.goes_on = Arc::new(AtomicBool::new(true));
        Some(ToCopy {
            id,
            from: file.from.clone(),
            goes_on: Arc::clone(&file.goes_on),
        })
    }

    /// How far the copy is, or why there is none. False when nobody waits for it any more.
    pub(super) fn stands(&mut self, id: i64, size: Option<u64>, progress: FileProgress) -> bool {
        let Some(file) = self.chosen(id) else {
            return false;
        };
        file.size = size.unwrap_or(file.size);
        file.progress = progress;
        true
    }

    /// The name of a file that is being copied, and where it is copied from; `None` when nobody waits for it any more.
    pub(super) fn awaits(&mut self, id: i64) -> Option<(SafeFileName, PathBuf)> {
        self.chosen(id)
            .map(|file| (file.name.clone(), file.from.clone()))
    }

    /// The copy is there.
    pub(super) fn copied(&mut self, id: i64, file: NewEventFile) {
        if let Some(row) = self.rows.iter_mut().find(|row| row.id == id) {
            row.is = Is::Copied(file);
        }
    }

    /// The copy, which came from here, could not be kept after all.
    pub(super) fn not_kept(&mut self, id: i64, from: PathBuf, progress: FileProgress) {
        let Some(row) = self.rows.iter_mut().find(|row| row.id == id) else {
            return;
        };
        if let Is::Copied(file) = &row.is {
            row.is = Is::Chosen(Chosen {
                name: SafeFileName::new(&file.name),
                from,
                size: file.size,
                progress,
                goes_on: Arc::new(AtomicBool::new(false)),
            });
        }
    }

    /// The user takes one out. False when it is not there.
    pub(super) fn takes_out(&mut self, id: i64) -> bool {
        let Some(place) = self.rows.iter().position(|row| row.id == id) else {
            return false;
        };
        match self.rows.remove(place).is {
            Is::There(file) => {
                self.known.extend(SeenFile::among(&self.had, &file.id));
                self.removed.push(file.id);
            }
            Is::Chosen(file) => file.goes_on.store(false, Ordering::Relaxed),
            Is::Copied(_) | Is::CutOff(_) => {}
        }
        true
    }

    /// The event has these. Those the user took out stay out.
    pub(super) fn has(&mut self, files: Vec<EventFile>) {
        let is_there = |row: &Row| matches!(row.is, Is::There(_));
        let (before, own): (Vec<Row>, Vec<Row>) = std::mem::take(&mut self.rows)
            .into_iter()
            .partition(is_there);
        let known = |file: &EventFile| {
            before.iter().find_map(|row| match &row.is {
                Is::There(there) if there.id == file.id => Some(row.id),
                _ => None,
            })
        };
        // One that is gone from it stays known as it was.
        for file in &mut self.known {
            if let Some(now) = SeenFile::among(&files, &file.id) {
                *file = now;
            }
        }
        self.had.clone_from(&files);
        for file in files {
            if !self.removed.contains(&file.id) {
                self.rows.push(Row {
                    id: known(&file).unwrap_or_else(number),
                    is: Is::There(file),
                });
            }
        }
        self.rows.extend(own);
    }

    /// The event is gone, and what stands in the form becomes a new one: its own files went with it.
    pub(super) fn becomes_new(&mut self) {
        self.rows.retain(|row| !matches!(row.is, Is::There(_)));
        self.removed.clear();
        self.known.clear();
        self.had.clear();
    }

    /// Nobody waits any more for what is being copied.
    pub(super) fn stops(&mut self) {
        for row in &mut self.rows {
            if let Is::Chosen(file) = &row.is {
                file.goes_on.store(false, Ordering::Relaxed);
                row.is = Is::CutOff(file.name.clone());
            }
        }
    }

    /// One is being copied.
    pub(super) fn is_coming(&self) -> bool {
        self.rows.iter().any(|row| match &row.is {
            Is::Chosen(file) => matches!(
                file.progress,
                FileProgress::Waiting | FileProgress::Uploading { .. }
            ),
            _ => false,
        })
    }

    /// One could not be copied: it is not in the event, and nobody may think that it is.
    pub(super) fn lacks_one(&self) -> bool {
        self.rows.iter().any(|row| match &row.is {
            Is::Chosen(file) => matches!(
                file.progress,
                FileProgress::Failed(_) | FileProgress::Refused { .. }
            ),
            Is::CutOff(_) => true,
            Is::There(_) | Is::Copied(_) => false,
        })
    }

    /// my-mail has copies for it.
    pub(super) fn has_copies(&self) -> bool {
        self.rows.iter().any(|row| matches!(row.is, Is::Copied(_)))
    }
}

impl fmt::Debug for Tray {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Tray({} files)", self.rows.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn there(id: &str, name: &str) -> EventFile {
        EventFile {
            id: id.parse().unwrap(),
            name: SafeFileName::new(name),
            size: Some(7),
            at: FileAt::There,
        }
    }

    fn copy(name: &str) -> NewEventFile {
        NewEventFile {
            copy: format!("copy of {name}"),
            name: name.to_owned(),
            size: 5,
            sha256: [1; 32],
        }
    }

    fn names(tray: &Tray) -> Vec<String> {
        let shown = tray.shown().into_iter();
        shown.map(|file| file.name.as_str().to_owned()).collect()
    }

    #[test]
    fn a_file_is_waited_for_until_it_is_copied() {
        let mut tray = Tray::default();
        assert!(tray.work().is_empty() && tray.work().wish().is_none());
        let plan = tray.chooses("/home/lena/plan.pdf".into());
        assert!(tray.is_coming() && !tray.lacks_one() && !tray.has_copies());
        // Something was done already: were my-mail to end now, it is told.
        assert_eq!(tray.work().unfinished, ["plan.pdf"]);
        assert!(tray.stands(plan.id, Some(10), FileProgress::Uploading { sent: 4 }));
        let shown = &tray.shown()[0];
        assert_eq!(
            (shown.size, &shown.progress),
            (Some(10), &FileProgress::Uploading { sent: 4 })
        );
        let (name, from) = tray.awaits(plan.id).unwrap();
        assert_eq!((name.as_str(), from), ("plan.pdf", plan.from));
        tray.copied(plan.id, copy("plan.pdf"));
        assert!(!tray.is_coming() && !tray.lacks_one() && tray.has_copies());
        assert!(tray.awaits(plan.id).is_none());
        assert_eq!(tray.work().wish().unwrap().add, [copy("plan.pdf")]);
        assert_eq!(tray.shown()[0].id, plan.id, "it is the same file");
        assert!(!format!("{tray:?} {:?}", tray.shown()).contains("plan"));
    }

    #[test]
    fn one_that_failed_is_tried_again_and_one_that_is_too_large_is_not() {
        let mut tray = Tray::default();
        let plan = tray.chooses("/home/lena/plan.pdf".into());
        assert!(tray.tries_again(plan.id).is_none(), "it is on its way");
        tray.stands(plan.id, None, FileProgress::Failed(FileFault::Unreadable));
        assert!(tray.lacks_one() && !tray.is_coming());
        let again = tray.tries_again(plan.id).unwrap();
        assert_eq!((again.id, &again.from), (plan.id, &plan.from));
        assert!(again.goes_on.load(Ordering::Relaxed) && tray.is_coming());

        tray.stands(plan.id, Some(9), FileProgress::Refused { limit: 5 });
        assert!(tray.lacks_one() && tray.tries_again(plan.id).is_none());
        assert!(tray.tries_again(-1).is_none());
        assert!(!tray.stands(-1, None, FileProgress::Waiting));

        // The disk has no room for the row: it is as if it had not been copied.
        let table = tray.chooses("/home/lena/table.ods".into());
        tray.copied(table.id, copy("table.ods"));
        let full = FileProgress::Failed(FileFault::DiskFull);
        tray.not_kept(table.id, table.from.clone(), full.clone());
        assert_eq!(tray.shown()[1].progress, full);
        assert_eq!(tray.tries_again(table.id).unwrap().from, table.from);
        tray.not_kept(-1, "x".into(), full);
        assert_eq!(names(&tray), ["plan.pdf", "table.ods"]);
    }

    #[test]
    fn what_is_taken_out_is_stopped_or_goes_from_the_event() {
        let mut tray = Tray::default();
        tray.has(vec![there("1", "old.pdf"), there("2", "stays.pdf")]);
        let new = tray.chooses("/home/lena/new.pdf".into());
        assert_eq!(names(&tray), ["old.pdf", "stays.pdf", "new.pdf"]);
        assert!(tray.work().unfinished.len() == 1 && tray.work().added.is_empty());
        assert!(tray.takes_out(new.id) && !new.goes_on.load(Ordering::Relaxed));
        assert!(!tray.takes_out(new.id));
        assert!(tray.work().is_empty(), "nothing is different any more");

        let (old, stays) = (tray.shown()[0].id, tray.shown()[1].id);
        assert!(tray.takes_out(old));
        let removed: Vec<RemoteId> = vec!["1".parse().unwrap()];
        assert_eq!(tray.work().wish().unwrap().remove, removed);
        // The event is read again, and has one more.
        tray.has(vec![
            there("1", "old.pdf"),
            there("3", "theirs.pdf"),
            there("2", "stays.pdf"),
        ]);
        assert_eq!(names(&tray), ["theirs.pdf", "stays.pdf"]);
        assert_eq!(tray.shown()[1].id, stays, "its card stays the same one");
        // Somebody attached another one like it, before it.
        tray.has(vec![there("4", "old.pdf"), there("1", "old.pdf")]);
        let wish = tray.work().wish().unwrap();
        assert_eq!(wish.seen_at, None, "that is for whoever sends it to say");
        let [known] = wish.known.as_slice() else {
            panic!("{wish:?}")
        };
        assert_eq!((known.place, known.of), (1, 2));
        tray.has(vec![there("4", "old.pdf")]);
        assert_eq!(tray.work().known, wish.known, "it is gone already");

        tray.becomes_new();
        assert!(names(&tray).is_empty() && tray.work().is_empty());
    }

    #[test]
    fn what_was_kept_comes_back_and_what_was_cut_off_says_so() {
        let mut tray = Tray::default();
        tray.has(vec![there("1", "old.pdf")]);
        let old = tray.shown()[0].id;
        tray.takes_out(old);
        let plan = tray.chooses("/home/lena/plan.pdf".into());
        tray.copied(plan.id, copy("plan.pdf"));
        let late = tray.chooses("/home/lena/late.zip".into());
        let work = tray.work();
        let text = serde_json::to_string(&work).unwrap();
        assert!(!text.contains("lena"), "where it was is not kept: {text}");
        let mut back = Tray::of(&serde_json::from_str(&text).unwrap());
        assert_eq!(names(&back), ["plan.pdf", "late.zip"]);
        assert!(back.lacks_one() && back.has_copies() && !back.is_coming());
        let cut_off = back.shown()[1].clone();
        assert_eq!(cut_off.progress, FileProgress::Failed(FileFault::CutOff));
        assert!(back.work() == work);
        assert!(back.tries_again(cut_off.id).is_none());

        // Thrown away while it is copied, and brought back: the same.
        tray.stops();
        assert!(!late.goes_on.load(Ordering::Relaxed) && !tray.is_coming());
        assert_eq!(names(&tray), names(&back));
        assert!(tray.work() == work);
    }

    #[test]
    fn a_link_says_where_it_leads() {
        let leads = |at| {
            link_host(&EventFile {
                at,
                ..there("1", "drive.example.com")
            })
        };
        let link = |address: &str| leads(FileAt::Link(address.to_owned()));
        for (address, host) in [
            ("https://drive.example.com/plan", "drive.example.com"),
            // What stands before the host is no host.
            (
                "https://drive.example.com@files.example.org/plan",
                "files.example.org",
            ),
            ("https://DRIVE.example.com:8443/", "drive.example.com"),
            // The first letter is a Cyrillic one.
            ("https://\u{430}pple.example/", "xn--pple-43d.example"),
        ] {
            assert_eq!(link(address).as_deref(), Some(host), "{address}");
        }
        assert_eq!(link("no address"), None);
        assert_eq!(leads(FileAt::There), None);
        assert_eq!(leads(FileAt::Elsewhere), None);
    }

    #[test]
    fn a_name_is_never_more_than_a_name() {
        let mut tray = Tray::default();
        tray.chooses("/".into());
        let work = FileWork {
            unfinished: vec!["../../.bashrc".to_owned()],
            ..FileWork::default()
        };
        for file in tray.shown().iter().chain(&Tray::of(&work).shown()) {
            assert!(!file.name.as_str().is_empty() && !file.name.as_str().contains('/'));
        }
        let act = FileAct::Save {
            file: "1".parse().unwrap(),
            to: "/home/lena/plan.pdf".into(),
        };
        assert_eq!(format!("{act:?}"), "Save");
    }
}
