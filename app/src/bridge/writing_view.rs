//! What Settings → Writing shows and changes (DESIGN §3.9, ARCHITECTURE §9.7): the signatures, which
//! one each account starts with, and how long a message waits after Send. Plain Rust, tested without
//! Qt.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use my_mail_compose::PictureSource;
use my_mail_core::writing::{
    PictureFrom, SignatureId, SignatureRow, Signatures, UndoWindow, WritingCommand, WritingEvent,
    picture_name,
};
use my_mail_core::{Chosen, Command, Event, FileChoice, ParentWindow, SettingChange, Settings};

use super::mail_data::MailData;
use super::reading_text::{clean, reason};
use super::reading_view::{Notice, Offer};
use super::values::Indexes;

/// Requests to the file chooser are numbered from here: the answers go to every object that asks for
/// files.
const FIRST_REQUEST: u64 = 2 << 32;

/// What a new signature is called until the user names it.
const NEW_NAME: &str = "New signature";

/// The properties of `Writing`, but for the text itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Face {
    pub(crate) signature_names: Vec<String>,
    pub(crate) current: i32,
    pub(crate) account_titles: Vec<String>,
    pub(crate) new_choices: Indexes,
    pub(crate) reply_choices: Indexes,
    pub(crate) undo_time: i32,
}

/// What the object does after a call.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Effect {
    Send(Command),
    Set(SettingChange),
    /// The editor reads the text again.
    Replaced,
    /// A picture of the signatures, by name; it is put at the cursor or not.
    Picture(String, Arc<[u8]>, bool),
    Tell(Notice),
}

/// The page.
#[derive(Default)]
pub(crate) struct WritingView {
    data: MailData,
    signatures: Signatures,
    current: Option<SignatureId>,
    /// One was asked for: it is chosen when it comes.
    adding: bool,
    /// What the editor held last of each that was changed. It is newer than what the core says, which
    /// may be its answer to a text before.
    typed: HashMap<SignatureId, String>,
    /// The pictures of the signatures, by their names in the texts.
    pictures: Vec<(String, Arc<[u8]>)>,
    requests: u64,
    choosing: HashMap<u64, SignatureId>,
    effects: Vec<Effect>,
}

/// The names of the choices of "Undo send".
pub(crate) fn undo_times() -> Vec<String> {
    let name = |window: UndoWindow| match window.duration().as_secs() {
        0 => "Off".to_owned(),
        seconds => format!("{seconds} s"),
    };
    UndoWindow::ALL.into_iter().map(name).collect()
}

fn place(at: Option<usize>) -> i32 {
    at.and_then(|at| i32::try_from(at).ok()).unwrap_or(-1)
}

impl WritingView {
    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    fn send(&mut self, command: WritingCommand) {
        self.effects.push(Effect::Send(Command::Writing(command)));
    }

    pub(crate) fn apply(&mut self, event: &Event) {
        match event {
            Event::Accounts(_) => {
                self.data.apply(event);
            }
            Event::Writing(WritingEvent::Signatures(signatures)) => self.told(signatures),
            Event::Writing(WritingEvent::SignaturePicture {
                content_id,
                picture,
                place,
            }) => {
                // Asked for in one signature, and another was chosen since: it is known, no more.
                let here = place.is_some() && *place == self.current;
                let name = picture_name(&PictureSource::Inline(content_id.clone()));
                let bytes: Arc<[u8]> = picture.bytes().into();
                self.pictures.retain(|(known, _)| *known != name);
                self.pictures.push((name.clone(), Arc::clone(&bytes)));
                self.effects.push(Effect::Picture(name, bytes, here));
            }
            Event::Writing(WritingEvent::SignaturesFailed(problem)) => {
                self.adding = false;
                let text = format!("Couldn't save the signatures. {}", reason(problem.reason));
                self.effects.push(Effect::Tell(Notice::error(text)));
            }
            Event::Writing(WritingEvent::SignaturePictureRefused { .. }) => {
                let text = "This picture can't be shown in a signature.".to_owned();
                self.effects.push(Effect::Tell(Notice::error(text)));
            }
            Event::FileChosen { request, chosen } => self.chosen(*request, chosen),
            _ => {}
        }
    }

    fn told(&mut self, signatures: &Signatures) {
        let (before, old) = (self.current, self.at(self.current));
        let known: Vec<SignatureId> = self.signatures.all.iter().map(|row| row.id).collect();
        self.signatures.clone_from(signatures);
        self.typed
            .retain(|id, _| signatures.all.iter().any(|row| row.id == *id));
        let new = signatures.all.iter().find(|row| !known.contains(&row.id));
        if let Some(new) = new.filter(|_| self.adding || self.current.is_none()) {
            self.adding = false;
            // At the start all of them are new, and the first one is shown.
            self.current = if known.is_empty() {
                signatures.all.first().map(|row| row.id)
            } else {
                Some(new.id)
            };
        }
        if self.at(self.current).is_none() {
            // It was deleted: the one in its place, or the last.
            let last = signatures.all.len().checked_sub(1);
            let next = last.map(|last| old.unwrap_or(0).min(last));
            self.current = next.map(|next| signatures.all[next].id);
        }
        if self.current != before {
            self.replaced();
        }
    }

    fn at(&self, id: Option<SignatureId>) -> Option<usize> {
        self.signatures
            .all
            .iter()
            .position(|row| Some(row.id) == id)
    }

    fn row(&self) -> Option<&SignatureRow> {
        self.at(self.current).map(|at| &self.signatures.all[at])
    }

    pub(crate) fn html(&self) -> String {
        let Some(row) = self.row() else {
            return String::new();
        };
        match self.typed.get(&row.id) {
            Some(typed) => super::paste::editor_html(typed).unwrap_or_else(|| row.html.clone()),
            None => row.html.clone(),
        }
    }

    pub(crate) fn select(&mut self, index: usize) {
        let id = self.signatures.all.get(index).map(|row| row.id);
        if id.is_some() && id != self.current {
            self.current = id;
            self.replaced();
        }
    }

    /// The editor reads the text again, and after that gets the pictures in it.
    fn replaced(&mut self) {
        self.effects.push(Effect::Replaced);
        self.show_pictures();
    }

    /// The pictures of the signatures, for an editor that has none yet.
    pub(crate) fn show_pictures(&mut self) {
        let pictures = self.pictures.iter();
        self.effects.extend(
            pictures.map(|(name, bytes)| Effect::Picture(name.clone(), Arc::clone(bytes), false)),
        );
    }

    pub(crate) fn add(&mut self) {
        let taken = |name: &str| self.signatures.all.iter().any(|row| row.name == name);
        let numbered = (2..).map(|number| format!("{NEW_NAME} {number}"));
        let mut names = std::iter::once(NEW_NAME.to_owned()).chain(numbered);
        if let Some(name) = names.find(|name| !taken(name)) {
            self.adding = true;
            self.send(WritingCommand::AddSignature { name });
        }
    }

    /// An empty name is none: the old one stays.
    pub(crate) fn rename(&mut self, name: &str) {
        let name = name.trim();
        if let (Some(signature), false) = (self.current, name.is_empty()) {
            self.send(WritingCommand::RenameSignature {
                signature,
                name: name.to_owned(),
            });
        }
    }

    pub(crate) fn remove(&mut self) {
        let Some((id, name)) = self.row().map(|row| (row.id, clean(&row.name))) else {
            return;
        };
        self.send(WritingCommand::RemoveSignature { signature: id });
        self.effects.push(Effect::Tell(Notice {
            text: format!("Signature \u{201c}{name}\u{201d} deleted"),
            offer: Some((
                "Undo",
                Offer::Send(Command::Writing(WritingCommand::UndoRemoveSignature)),
            )),
            error: false,
            undoable: true,
        }));
    }

    /// What the editor holds.
    pub(crate) fn set_html(&mut self, html: String) {
        if let Some(signature) = self.current {
            self.typed.insert(signature, html.clone());
            self.send(WritingCommand::ChangeSignature { signature, html });
        }
    }

    pub(crate) fn choose_picture(&mut self, window: ParentWindow) {
        let Some(signature) = self.current else {
            return;
        };
        self.requests += 1;
        let request = FIRST_REQUEST + self.requests;
        self.choosing.insert(request, signature);
        self.effects.push(Effect::Send(Command::ChooseFile {
            request,
            choice: FileChoice::Open { pictures: true },
            window,
        }));
    }

    fn chosen(&mut self, request: u64, chosen: &Chosen) {
        let Some(signature) = self.choosing.remove(&request) else {
            return;
        };
        match chosen {
            Chosen::Files(files) => self.attach_to(signature, files.clone()),
            Chosen::Path(file) => self.attach_to(signature, vec![file.clone()]),
            Chosen::Cancelled => {}
            Chosen::Failed => {
                let text = "Couldn't open the file chooser.".to_owned();
                self.effects.push(Effect::Tell(Notice::error(text)));
            }
        }
    }

    fn attach_to(&mut self, signature: SignatureId, files: Vec<PathBuf>) {
        for file in files {
            self.send(WritingCommand::AttachSignaturePicture {
                signature,
                picture: PictureFrom::File(file),
            });
        }
    }

    /// Takes the pictures on the clipboard.
    pub(crate) fn attach(&mut self, files: Vec<PathBuf>, bytes: Option<Vec<u8>>) {
        let Some(signature) = self.current else {
            return;
        };
        if !files.is_empty() {
            self.attach_to(signature, files);
        } else if let Some(bytes) = bytes {
            self.send(WritingCommand::AttachSignaturePicture {
                signature,
                picture: PictureFrom::Bytes(bytes),
            });
        }
    }

    /// An account starts with this signature; `None` for none.
    pub(crate) fn choose(&mut self, account: usize, replies: bool, signature: Option<usize>) {
        let Some(choice) = self.signatures.choices.get(account) else {
            return;
        };
        let signature = match signature.map(|at| self.signatures.all.get(at)) {
            Some(None) => return,
            Some(Some(row)) => Some(row.id),
            None => None,
        };
        self.send(WritingCommand::ChooseSignature {
            account: choice.account,
            replies,
            signature,
        });
    }

    pub(crate) fn set_undo_time(&mut self, index: usize) {
        if let Some(window) = UndoWindow::ALL.get(index) {
            self.effects
                .push(Effect::Set(SettingChange::UndoSend(*window)));
        }
    }

    pub(crate) fn face(&self, settings: &Settings) -> Face {
        let choices = &self.signatures.choices;
        let title = |id| {
            let address = self
                .data
                .account(id)
                .map_or("", |account| &*account.address);
            match self.data.name(id) {
                // Two of a kind are called by their addresses.
                name if name == address => name.to_owned(),
                name => format!("{name} · {address}"),
            }
        };
        Face {
            signature_names: (self.signatures.all.iter())
                .map(|row| clean(&row.name))
                .collect(),
            current: place(self.at(self.current)),
            account_titles: choices.iter().map(|one| title(one.account)).collect(),
            new_choices: Indexes(
                choices
                    .iter()
                    .map(|one| place(self.at(one.for_new)))
                    .collect(),
            ),
            reply_choices: Indexes(
                (choices.iter())
                    .map(|one| place(self.at(one.for_replies)))
                    .collect(),
            ),
            undo_time: place(
                UndoWindow::ALL
                    .iter()
                    .position(|window| *window == settings.undo_send),
            ),
        }
    }
}

#[cfg(test)]
#[path = "writing_view_tests.rs"]
mod tests;
