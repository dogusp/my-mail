//! What Settings → Writing shows and changes (DESIGN §3.9, ARCHITECTURE §9.7): the signatures, which
//! one each account starts with, and how long a message waits after Send. Plain Rust, tested without
//! Qt.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use my_mail_compose::PictureSource;
use my_mail_core::writing::{
    PictureFrom, SignatureChange, SignatureId, SignatureRow, Signatures, UndoWindow,
    WritingCommand, WritingEvent, picture_name,
};
use my_mail_core::{
    AccountId, Chosen, Command, Event, FileChoice, ParentWindow, Problem, SettingChange, Settings,
};

use super::mail_data::MailData;
use super::part_missing;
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
    /// What stands above the text when a part of it is missing.
    pub(crate) text_missing: &'static str,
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
    /// One was asked for. It is on the page at once, below the others, and what is done to it until the core
    /// has it waits for that: nobody writes into a name that is replaced under their hands.
    adding: Option<Adding>,
    /// The names that were changed, until the core says them too.
    renamed: HashMap<SignatureId, String>,
    data: MailData,
    signatures: Signatures,
    current: Option<SignatureId>,
    /// What the editor held last of each that was changed. It is newer than what the core says, which
    /// may be its answer to a text before.
    typed: HashMap<SignatureId, String>,
    /// Those whose name or text could not be written down.
    unsaved_names: HashSet<SignatureId>,
    unsaved_texts: HashSet<SignatureId>,
    /// Of what was pasted into the text on the page only the words came.
    pasted_in_part: bool,
    /// The pictures of the signatures, by their names in the texts.
    pictures: Vec<(String, Arc<[u8]>)>,
    requests: u64,
    choosing: HashMap<u64, SignatureId>,
    effects: Vec<Effect>,
}

/// A signature the core does not have yet.
struct Adding {
    /// What the core will call it.
    name: String,
    /// It is the one in the editor.
    chosen: bool,
    later: Vec<Later>,
    /// The core could not make it. It stays on the page with all that was typed, and is asked for again.
    failed: bool,
}

/// What is done to it when the core has it, in this order.
enum Later {
    Rename(String),
    Change(String),
    ChoosePicture(ParentWindow),
    Attach(PictureFrom),
    Choose(AccountId, bool),
    Remove,
}

impl Adding {
    /// It was deleted before the core had it.
    fn is_removed(&self) -> bool {
        self.later
            .iter()
            .any(|later| matches!(later, Later::Remove))
    }

    fn name(&self) -> &str {
        let renamed = self.later.iter().rev().find_map(|later| match later {
            Later::Rename(name) => Some(name),
            _ => None,
        });
        renamed.unwrap_or(&self.name)
    }

    fn html(&self) -> &str {
        let changed = self.later.iter().rev().find_map(|later| match later {
            Later::Change(html) => Some(&**html),
            _ => None,
        });
        changed.unwrap_or_default()
    }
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
            Event::Writing(WritingEvent::SignaturesFailed { change, problem }) => {
                self.failed(change, problem);
            }
            Event::Writing(WritingEvent::SignaturePictureRefused { .. }) => {
                let text = "This picture can't be shown in a signature.".to_owned();
                self.effects.push(Effect::Tell(Notice::error(text)));
            }
            Event::FileChosen { request, chosen } => self.chosen(*request, chosen),
            _ => {}
        }
    }

    /// Nothing that was typed goes: the page still has it, and it can be asked for again.
    fn failed(&mut self, change: &SignatureChange, problem: &Problem) {
        let again = match change {
            SignatureChange::Added(name) => {
                match self.adding.as_mut().filter(|new| new.name == *name) {
                    Some(new) if new.is_removed() => {
                        // Nobody wants it any more.
                        self.drop_new();
                        return;
                    }
                    Some(new) => {
                        new.failed = true;
                        true
                    }
                    None => false,
                }
            }
            SignatureChange::Renamed(id) => {
                self.renamed.contains_key(id) && {
                    self.unsaved_names.insert(*id);
                    true
                }
            }
            SignatureChange::Changed(id) => {
                self.typed.contains_key(id) && {
                    self.unsaved_texts.insert(*id);
                    true
                }
            }
            SignatureChange::Other => false,
        };
        let text = format!(
            "Couldn't save the signatures. {}",
            reason(problem.reason, self.data.server_name(None))
        );
        self.effects.push(Effect::Tell(Notice {
            offer: again.then_some(("Try again", Offer::SaveSignatures)),
            ..Notice::error(text)
        }));
    }

    /// Asks again for what could not be written down, as it is now.
    pub(crate) fn save_again(&mut self) {
        self.add_again();
        for id in std::mem::take(&mut self.unsaved_names) {
            if let Some(name) = self.renamed.get(&id).cloned() {
                self.rename_to(id, name);
            }
        }
        for id in std::mem::take(&mut self.unsaved_texts) {
            if let Some(html) = self.typed.get(&id).cloned() {
                self.change(id, html);
            }
        }
    }

    fn add_again(&mut self) {
        let failed = self.adding.as_mut().filter(|new| new.failed);
        if let Some(new) = failed {
            new.failed = false;
            let name = new.name.clone();
            self.send(WritingCommand::AddSignature { name });
        }
    }

    /// What is done to the new one waits for the core to have it, which is asked again when it failed.
    fn do_later(&mut self, what: impl IntoIterator<Item = Later>) {
        if let Some(new) = &mut self.adding {
            new.later.extend(what);
            self.add_again();
        }
    }

    /// The new one is not made any more.
    fn drop_new(&mut self) {
        if self.adding.take().is_some_and(|new| new.chosen) {
            self.replaced();
        }
    }

    fn told(&mut self, signatures: &Signatures) {
        let (mut before, old) = (self.current, self.at(self.current));
        let known: Vec<SignatureId> = self.signatures.all.iter().map(|row| row.id).collect();
        self.signatures.clone_from(signatures);
        self.typed
            .retain(|id, _| signatures.all.iter().any(|row| row.id == *id));
        self.renamed.retain(|id, name| {
            let row = signatures.all.iter().find(|row| row.id == *id);
            row.is_some_and(|row| row.name != *name)
        });
        self.unsaved_names
            .retain(|id| self.renamed.contains_key(id));
        self.unsaved_texts.retain(|id| self.typed.contains_key(id));
        let mut new = signatures.all.iter().filter(|row| !known.contains(&row.id));
        // One that was deleted may come back meanwhile; the core puts a new one last.
        let asked = self.adding.as_ref().map(|adding| &adding.name);
        let added = new.clone().rfind(|row| Some(&row.name) == asked);
        if let Some(id) = added.map(|row| row.id)
            && let Some(adding) = self.adding.take()
        {
            if adding.chosen {
                before = Some(id);
            }
            self.added(id, adding);
        }
        if self.current.is_none() {
            // At the start all of them are new, and the first one is shown.
            self.current = new.next().map(|row| row.id);
        }
        if self.at(self.current).is_none() {
            // It was deleted: the one in its place, or the last.
            let last = signatures.all.len().checked_sub(1);
            let next = last.map(|last| old.unwrap_or(0).min(last));
            self.current = next.map(|next| signatures.all[next].id);
        }
        if self.current != before && !self.new_is_chosen() {
            self.replaced();
        }
    }

    /// The core has the signature that was asked for: what was done to it meanwhile is done now. The editor
    /// has its text already.
    fn added(&mut self, id: SignatureId, adding: Adding) {
        if adding.chosen {
            self.current = Some(id);
        }
        for later in adding.later {
            match later {
                Later::Rename(name) => self.rename_to(id, name),
                Later::Change(html) => self.change(id, html),
                Later::ChoosePicture(window) => self.choose_picture_for(id, window),
                Later::Attach(picture) => self.send(WritingCommand::AttachSignaturePicture {
                    signature: id,
                    picture,
                }),
                Later::Choose(account, replies) => self.send(WritingCommand::ChooseSignature {
                    account,
                    replies,
                    signature: Some(id),
                }),
                Later::Remove => self.remove_one(id),
            }
        }
    }

    fn new_is_chosen(&self) -> bool {
        self.adding.as_ref().is_some_and(|adding| adding.chosen)
    }

    /// The names on the page.
    fn names(&self) -> Vec<String> {
        let kept = self.signatures.all.iter().map(|row| self.name_of(row));
        let new = self.adding.as_ref().map(Adding::name);
        kept.chain(new).map(str::to_owned).collect()
    }

    fn name_of<'a>(&'a self, row: &'a SignatureRow) -> &'a str {
        self.renamed.get(&row.id).unwrap_or(&row.name)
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
        if let Some(adding) = self.adding.as_ref().filter(|adding| adding.chosen) {
            return super::paste::editor_html(adding.html()).unwrap_or_default();
        }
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
        let was_new = self.new_is_chosen();
        let to_new = index == self.signatures.all.len() && self.adding.is_some();
        if to_new != was_new && (to_new || id.is_some()) || id.is_some() && id != self.current {
            if let Some(adding) = &mut self.adding {
                adding.chosen = to_new;
            }
            self.current = id.or(self.current);
            self.replaced();
        }
    }

    /// The editor reads the text again, and after that gets the pictures in it.
    fn replaced(&mut self) {
        self.pasted_in_part = false;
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

    /// Another signature, chosen at once. One at a time: until the core has the last one, that is the new one.
    pub(crate) fn add(&mut self) {
        if self.adding.is_some() {
            self.select(self.signatures.all.len());
            self.add_again();
            return;
        }
        let names = self.names();
        let numbered = (2..).map(|number| format!("{NEW_NAME} {number}"));
        let mut free = std::iter::once(NEW_NAME.to_owned()).chain(numbered);
        if let Some(name) = free.find(|name| !names.contains(name)) {
            self.send(WritingCommand::AddSignature { name: name.clone() });
            self.adding = Some(Adding {
                name,
                chosen: true,
                later: Vec::new(),
                failed: false,
            });
            self.replaced();
        }
    }

    /// An empty name is none: the old one stays.
    pub(crate) fn rename(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let name = name.to_owned();
        if self.new_is_chosen() {
            self.do_later([Later::Rename(name)]);
        } else if let Some(signature) = self.current {
            self.rename_to(signature, name);
        }
    }

    /// The page has the name at once; the core's answer then changes nothing that is typed since.
    fn rename_to(&mut self, signature: SignatureId, name: String) {
        self.renamed.insert(signature, name.clone());
        self.unsaved_names.remove(&signature);
        self.send(WritingCommand::RenameSignature { signature, name });
    }

    pub(crate) fn remove(&mut self) {
        if self
            .adding
            .as_ref()
            .is_some_and(|new| new.chosen && new.failed)
        {
            self.drop_new();
        } else if self.new_is_chosen() {
            self.do_later([Later::Remove]);
        } else if let Some(id) = self.current {
            self.remove_one(id);
        }
    }

    fn remove_one(&mut self, id: SignatureId) {
        let row = self.at(Some(id)).map(|at| &self.signatures.all[at]);
        let Some(name) = row.map(|row| clean(self.name_of(row))) else {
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

    /// Of what was pasted into the text only the words came.
    pub(crate) fn pasted_in_part(&mut self) {
        self.pasted_in_part = true;
    }

    /// Whether a part of the text on the page is missing. All of a new one is there.
    fn is_missing(&self) -> bool {
        self.pasted_in_part || !self.new_is_chosen() && self.row().is_some_and(|row| row.is_missing)
    }

    /// What the editor holds.
    pub(crate) fn set_html(&mut self, html: String) {
        if self.new_is_chosen() {
            self.do_later([Later::Change(html)]);
        } else if let Some(signature) = self.current {
            self.change(signature, html);
        }
    }

    fn change(&mut self, signature: SignatureId, html: String) {
        self.typed.insert(signature, html.clone());
        self.unsaved_texts.remove(&signature);
        self.send(WritingCommand::ChangeSignature { signature, html });
    }

    pub(crate) fn choose_picture(&mut self, window: ParentWindow) {
        if self.new_is_chosen() {
            self.do_later([Later::ChoosePicture(window)]);
        } else if let Some(signature) = self.current {
            self.choose_picture_for(signature, window);
        }
    }

    fn choose_picture_for(&mut self, signature: SignatureId, window: ParentWindow) {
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
        let pictures: Vec<PictureFrom> = if files.is_empty() {
            bytes.map(PictureFrom::Bytes).into_iter().collect()
        } else {
            files.into_iter().map(PictureFrom::File).collect()
        };
        if self.new_is_chosen() {
            self.do_later(pictures.into_iter().map(Later::Attach));
        } else if let Some(signature) = self.current {
            for picture in pictures {
                self.send(WritingCommand::AttachSignaturePicture { signature, picture });
            }
        }
    }

    /// An account starts with this signature; `None` for none.
    pub(crate) fn choose(&mut self, account: usize, replies: bool, signature: Option<usize>) {
        let Some(choice) = self.signatures.choices.get(account) else {
            return;
        };
        let account = choice.account;
        if signature == Some(self.signatures.all.len()) && self.adding.is_some() {
            self.do_later([Later::Choose(account, replies)]);
            return;
        }
        let signature = match signature.map(|at| self.signatures.all.get(at)) {
            Some(None) => return,
            Some(Some(row)) => Some(row.id),
            None => None,
        };
        self.send(WritingCommand::ChooseSignature {
            account,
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
            signature_names: self.names().iter().map(|name| clean(name)).collect(),
            current: place(if self.new_is_chosen() {
                Some(self.signatures.all.len())
            } else {
                self.at(self.current)
            }),
            text_missing: part_missing::words(self.is_missing()),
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
