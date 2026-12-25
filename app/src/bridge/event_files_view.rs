//! The files of an event as they are shown (ARCHITECTURE §9.14): the cards of one that is looked at (DESIGN §3.28), with how far a download
//! is, and those of one that is written (§3.29), which are the cards of the writing window. Plain Rust, tested without Qt.
//!
//! The names are what others wrote: one line, without what turns text around.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use my_mail_core::calendar::{
    EventFile, FileAct, FileAt, FormFile, RemoteId, is_program, link_host,
};
use my_mail_core::writing::{FileFault, FileProgress, FileRow};
use my_mail_core::{Chosen, FileChoice, FileKind, FileState, ParentWindow};

use super::reading_text::{clean, file_line};
use super::writing_text::{Card, card};

/// Requests to the file chooser are numbered from here: the answers go to every object that asks for files.
const FIRST_REQUEST: u64 = 10 << 32;

/// What is said when the user's desktop has no window to choose files in.
pub(crate) const NO_CHOOSER: &str = "Couldn't open the file chooser.";

/// A number no other question for files has: every window of an event asks for itself.
pub(crate) fn next_request() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(FIRST_REQUEST);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The card of a file of an event that is looked at.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct FileCard {
    pub(crate) name: String,
    pub(crate) note: String,
    /// `ready`, `program`, `link`, `elsewhere`, `downloading` or `failed`.
    pub(crate) status: &'static str,
    /// How much of it is here, in thousandths.
    pub(crate) arrived: i32,
}

/// The files of the event that is looked at.
#[derive(Debug, Default)]
pub(crate) struct FilesView {
    files: Vec<EventFile>,
    /// Those that are on their way, or did not come.
    states: HashMap<RemoteId, FileState>,
    /// What was wanted of them last: to be saved here, or to be opened.
    wanted: HashMap<RemoteId, Option<PathBuf>>,
    /// Where one is to be saved is asked, by the number of the question.
    choosing: Option<(u64, RemoteId)>,
}

impl FilesView {
    pub(crate) fn hear(&mut self, files: &[EventFile]) {
        self.files = files.to_vec();
        let files = &self.files;
        self.states
            .retain(|id, _| files.iter().any(|file| file.id == *id));
    }

    /// Takes in how it goes with one; what is to be said of it.
    pub(crate) fn tell(&mut self, file: &RemoteId, state: &FileState) -> Option<String> {
        match state {
            FileState::Downloading { .. } | FileState::Failed(_)
                if self.files.iter().any(|one| one.id == *file) =>
            {
                self.states.insert(file.clone(), state.clone());
            }
            _ => {
                self.states.remove(file);
            }
        }
        match state {
            FileState::Saved(path) => {
                let name = path.file_name().map(|name| name.to_string_lossy());
                Some(format!("Saved {}", clean(&name.unwrap_or_default())))
            }
            // Nobody who can't see it would know that nothing came of it.
            FileState::Failed(_) => {
                let card = self.files.iter().find(|one| one.id == *file)?;
                let card = self.card(card);
                Some(format!("{}: {}", card.name, card.note))
            }
            _ => None,
        }
    }

    pub(crate) fn cards(&self) -> Vec<FileCard> {
        self.files.iter().map(|file| self.card(file)).collect()
    }

    fn card(&self, file: &EventFile) -> FileCard {
        let name = clean(file.name.as_str());
        let kind = match &file.at {
            FileAt::Elsewhere => {
                // It can't be had at all: it is named, and nothing is offered.
                return FileCard {
                    name,
                    note: "Can't be opened from here".to_owned(),
                    status: "elsewhere",
                    ..FileCard::default()
                };
            }
            FileAt::Link(_) => FileKind::CloudLink,
            FileAt::There if is_program(file) => FileKind::Program,
            FileAt::There => FileKind::File,
        };
        let state = self.states.get(&file.id);
        let (host, size) = (link_host(file), file.size.unwrap_or(0));
        let (mut note, status, progress) = file_line(kind, host.as_deref(), size, false, state);
        match state {
            // Nobody said how large it is.
            Some(FileState::Downloading { total: 0, .. }) => "Downloading…".clone_into(&mut note),
            None if file.size.is_none() && kind == FileKind::File => note.clear(),
            None if file.size.is_none() && kind == FileKind::Program => {
                "my-mail doesn't open programs".clone_into(&mut note);
            }
            _ => {}
        }
        FileCard {
            name,
            note,
            status,
            arrived: thousandths(progress),
        }
    }

    /// One is to be opened: what the core is asked for.
    pub(crate) fn open(&mut self, index: usize, window: ParentWindow) -> Option<FileAct> {
        let file = self.files.get(index)?;
        // What is in it can say later that it is a program.
        let opens = !is_program(file) && file.at != FileAt::Elsewhere;
        let file = opens.then(|| file.id.clone())?;
        self.wanted.insert(file.clone(), None);
        Some(FileAct::Open { file, window })
    }

    /// What did not work is tried once more.
    pub(crate) fn retry(&mut self, index: usize, window: ParentWindow) -> Option<FileAct> {
        let file = self.files.get(index)?.id.clone();
        match self.wanted.get(&file)? {
            Some(to) => Some(FileAct::Save {
                file,
                to: to.clone(),
            }),
            None => Some(FileAct::Open { file, window }),
        }
    }

    /// One is to be saved: the question where.
    pub(crate) fn save(&mut self, index: usize) -> Option<(u64, FileChoice)> {
        let file = self.files.get(index)?;
        if file.at != FileAt::There {
            return None;
        }
        let request = next_request();
        self.choosing = Some((request, file.id.clone()));
        Some((request, FileChoice::SaveAs(file.name.clone())))
    }

    /// What the user did in the file chooser, when it was asked for here: where it goes, or what is said.
    pub(crate) fn chosen(
        &mut self,
        request: u64,
        chosen: &Chosen,
    ) -> Option<Result<FileAct, &'static str>> {
        let (_, file) = self.choosing.take_if(|(asked, _)| *asked == request)?;
        match chosen {
            Chosen::Path(to) => {
                self.wanted.insert(file.clone(), Some(to.clone()));
                let to = to.clone();
                Some(Ok(FileAct::Save { file, to }))
            }
            Chosen::Failed => Some(Err(NO_CHOOSER)),
            Chosen::Files(_) | Chosen::Cancelled => None,
        }
    }
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "it is between 0 and 1, and a bar is a few hundred pixels long"
)]
fn thousandths(part: f64) -> i32 {
    (part.clamp(0.0, 1.0) * 1000.0) as i32
}

/// The card of a file in the form of an event.
pub(crate) fn form_card(file: &FormFile) -> Card {
    let mut card = card(&FileRow {
        id: file.id,
        name: file.name.clone(),
        size: file.size.unwrap_or(0),
        progress: file.progress.clone(),
        hidden: None,
    });
    if file.size.is_none() && file.progress == FileProgress::Ready {
        card.note.clear();
        card.short_note.clear();
    }
    if file.progress == FileProgress::Failed(FileFault::CutOff) {
        // Where it was is not kept: it can only be attached again.
        card.status = "refused";
    }
    card
}

/// The files the user chose to attach.
pub(crate) fn chosen_files(chosen: &Chosen) -> Vec<PathBuf> {
    match chosen {
        Chosen::Files(files) => files.clone(),
        Chosen::Path(file) => vec![file.clone()],
        Chosen::Cancelled | Chosen::Failed => Vec::new(),
    }
}

#[cfg(test)]
#[path = "event_files_view_tests.rs"]
mod tests;
