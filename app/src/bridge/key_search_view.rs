//! Looking for somebody's key (ARCHITECTURE §9.18; DESIGN §3.40). **Nothing is asked anywhere before "Look" is pressed.** Plain
//! Rust, tested without Qt.

use my_mail_core::keys::{KeyTrouble, KeysCommand, KeysDone, KeysEvent, KeysTask, KeysWork};
use my_mail_core::{
    Chosen, ClaimedAddress, Command, DisplayName, Event, FileChoice, Mailbox, ParentWindow,
};

use super::keys_text::{Asked, LIST, Whose, looked, not_theirs, over_in_file, trouble};
use super::message_text::first_name;
use super::reading_view::Notice;
use super::when::Calendar;

/// The file chooser's requests of this object: no other uses these numbers.
const FIRST_REQUEST: u64 = 5 << 32;

/// What the object does after a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(Command),
    Tell(Notice),
    /// The key is here: the panel closes.
    Finished,
}

/// What the object shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) title: String,
    pub(crate) message: String,
    pub(crate) places: String,
    pub(crate) busy: bool,
    pub(crate) result: String,
    pub(crate) result_note: String,
    pub(crate) found: bool,
    pub(crate) look_text: &'static str,
    pub(crate) file_problem: String,
}

#[derive(Debug, Default)]
pub(crate) struct KeySearchView {
    address: String,
    whose: Whose,
    /// What is waited for. An answer with another number is for somebody who was looked for before.
    work: Option<KeysTask>,
    /// What came of it: the sentence, what stands under it, and whether there is something to use.
    result: Option<(String, String, bool)>,
    file_problem: Option<String>,
    requests: u64,
    choosing: Option<u64>,
    effects: Vec<Effect>,
}

impl KeySearchView {
    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    fn work(&mut self, command: KeysCommand) {
        let task = KeysTask::next();
        self.work = Some(task);
        self.effects
            .push(Effect::Send(Command::Keys(task, command)));
    }

    /// For this person. Asks nobody.
    pub(crate) fn open(&mut self, address: &str, name: &str) {
        let who = Mailbox {
            name: DisplayName::new(name),
            address: ClaimedAddress::new(address),
        };
        let domain = address.rsplit_once('@').map_or("", |(_, domain)| domain);
        *self = Self {
            address: address.to_owned(),
            whose: Whose {
                name: who.label().to_owned(),
                first: if who.name.as_str().is_empty() {
                    who.label().to_owned()
                } else {
                    first_name(&who).to_owned()
                },
                domain: ClaimedAddress::new(domain).as_str().to_owned(),
            },
            // Numbers go on: an answer to what was asked before is nobody's.
            requests: self.requests,
            ..Self::default()
        };
    }

    /// It is closed. What still comes is for nobody.
    pub(crate) fn close(&mut self) {
        self.open("", "");
    }

    /// "Look", or "Look again".
    pub(crate) fn look(&mut self) {
        if self.work.is_none() && !self.address.is_empty() {
            self.result = None;
            let address = self.address.clone();
            self.work(KeysCommand::Look { address });
        }
    }

    /// "Use it".
    pub(crate) fn use_found(&mut self) {
        if self.work.is_none() && self.result.as_ref().is_some_and(|(.., found)| *found) {
            let address = self.address.clone();
            self.work(KeysCommand::UseFound { address });
        }
    }

    /// "Choose…".
    pub(crate) fn choose_file(&mut self, window: ParentWindow) {
        if self.work.is_some() || self.address.is_empty() {
            return;
        }
        self.requests += 1;
        let request = FIRST_REQUEST + self.requests;
        self.choosing = Some(request);
        self.effects.push(Effect::Send(Command::ChooseFile {
            request,
            choice: FileChoice::Key { own: false },
            window,
        }));
    }

    pub(crate) fn apply(&mut self, event: &Event, calendar: &Calendar) {
        match event {
            Event::Keys(KeysEvent::Looked {
                task,
                looked: found,
            }) if self.work == Some(*task) => {
                self.work = None;
                let (said, note) = looked(found, &self.whose, calendar);
                self.result = Some((said, note, found.offer.is_some()));
            }
            Event::Keys(KeysEvent::Done {
                task,
                done: KeysDone::Kept { .. },
            }) if self.work == Some(*task) => {
                self.work = None;
                self.effects.push(Effect::Finished);
            }
            Event::Keys(KeysEvent::NotDone { task, what, why }) if self.work == Some(*task) => {
                self.work = None;
                self.failed(*what, why, calendar);
            }
            Event::FileChosen { request, chosen } if self.choosing == Some(*request) => {
                self.choosing = None;
                self.chosen(chosen);
            }
            _ => {}
        }
    }

    fn failed(&mut self, what: KeysWork, why: &KeyTrouble, calendar: &Calendar) {
        let why = match why {
            KeyTrouble::Over(over) => over_in_file(over, &self.whose, calendar),
            KeyTrouble::NotTheirs => not_theirs(&self.whose),
            why => trouble(why, Asked::File),
        };
        if what == KeysWork::AddFromFile {
            self.file_problem = Some(why);
        } else {
            self.result = Some((why, String::new(), false));
        }
    }

    fn chosen(&mut self, chosen: &Chosen) {
        let file = match chosen {
            Chosen::Path(file) => file.clone(),
            Chosen::Files(files) if !files.is_empty() => files[0].clone(),
            Chosen::Files(_) | Chosen::Cancelled => return,
            Chosen::Failed => {
                let text = "Couldn't open the file chooser.".to_owned();
                self.effects.push(Effect::Tell(Notice::error(text)));
                return;
            }
        };
        self.file_problem = None;
        let address = self.address.clone();
        self.work(KeysCommand::AddFromFile { address, file });
    }

    pub(crate) fn face(&self) -> Face {
        let (result, result_note, found) = self.result.clone().unwrap_or_default();
        Face {
            title: format!("Find a key for {}", self.whose.name),
            message: format!(
                "Asking tells these places that you are looking for {}.",
                ClaimedAddress::new(&self.address).as_str()
            ),
            places: format!("{}, and {LIST}", self.whose.domain),
            busy: self.work.is_some(),
            look_text: if self.result.is_some() && !found {
                "Look again"
            } else {
                "Look"
            },
            result,
            result_note,
            found,
            file_problem: self.file_problem.clone().unwrap_or_default(),
        }
    }
}

#[cfg(test)]
#[path = "key_search_view_tests.rs"]
mod tests;
