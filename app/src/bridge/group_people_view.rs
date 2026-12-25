//! The panel "Add people…" of a group (DESIGN §3.38): who could be in it, with a box each. Plain Rust, tested without Qt.

use my_mail_core::contacts::{
    ContactGroupId, ContactId, ContactRow, ContactsCommand, ContactsEvent, Deed,
};
use my_mail_core::initials;

use super::contacts_doing::Does;
use super::contacts_text::{marks, people, second_line, spoken};

/// A row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Line {
    pub(crate) contact_key: String,
    pub(crate) name: String,
    pub(crate) second: String,
    pub(crate) initials: String,
    pub(crate) state: &'static str,
    pub(crate) marks: String,
    pub(crate) second_marks: String,
    pub(crate) spoken_name: String,
}

/// What the panel shows besides the rows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) title: &'static str,
    pub(crate) can_search: bool,
    pub(crate) boxes: bool,
    pub(crate) marked_row: i32,
    pub(crate) marked_text: String,
    pub(crate) empty_text: String,
    pub(crate) act_text: String,
    pub(crate) back_text: &'static str,
}

/// The panel.
#[derive(Debug, Default)]
pub(crate) struct PeopleView {
    group: Option<(ContactGroupId, String)>,
    request: u64,
    words: String,
    /// `None` until the core has said it.
    people: Option<Vec<ContactRow>>,
    /// The core was asked for other people and has not answered: those that are shown are not the ones that were typed.
    is_asked: bool,
    /// Enter was pressed meanwhile.
    entered_early: bool,
    marked: usize,
    /// Kept while something else is searched.
    ticked: Vec<ContactId>,
    effects: Vec<Does>,
}

impl PeopleView {
    pub(crate) fn take_effects(&mut self) -> Vec<Does> {
        std::mem::take(&mut self.effects)
    }

    pub(crate) fn open(&mut self, group: ContactGroupId, name: String) {
        *self = Self {
            request: self.request,
            group: Some((group, name)),
            ..Self::default()
        };
        self.ask();
    }

    fn ask(&mut self) {
        let Some((group, _)) = self.group else {
            return;
        };
        self.request += 1;
        self.is_asked = true;
        self.entered_early = false;
        let (request, words) = (self.request, self.words.clone());
        self.effects.push(Does::Send(ContactsCommand::Beside {
            request,
            group,
            words,
        }));
    }

    pub(crate) fn close(&mut self) {
        self.group = None;
        self.people = None;
        self.ticked.clear();
        self.words.clear();
    }

    pub(crate) fn apply(&mut self, event: &ContactsEvent) {
        if let ContactsEvent::Beside {
            request, people, ..
        } = event
            && *request == self.request
            && self.group.is_some()
        {
            self.people = Some(people.clone());
            self.marked = 0;
            self.is_asked = false;
            // Only where nobody else can be meant.
            if std::mem::take(&mut self.entered_early)
                && let [only] = &people[..]
                && !self.ticked.contains(&only.contact)
            {
                self.ticked.push(only.contact);
            }
        }
    }

    pub(crate) fn lines(&self) -> Vec<Line> {
        let line = |row: &ContactRow| {
            let second = second_line(&row.job, &row.company, &row.address);
            let is_on = self.ticked.contains(&row.contact);
            Line {
                contact_key: row.contact.raw().to_string(),
                name: row.name.clone(),
                initials: initials(&row.name, &row.address),
                state: if is_on { "on" } else { "off" },
                marks: marks(&row.name, &self.words),
                second_marks: marks(&second, &self.words),
                spoken_name: spoken(&[
                    &row.name,
                    &second,
                    if is_on { "chosen" } else { "not chosen" },
                ]),
                second,
            }
        };
        self.people.iter().flatten().map(line).collect()
    }

    pub(crate) fn face(&self) -> Face {
        let lines = self.lines();
        let is_empty = self.people.as_ref().is_some_and(Vec::is_empty);
        let marked = Some(self.marked).filter(|_| !self.is_asked && !lines.is_empty());
        Face {
            title: "Add people…",
            can_search: true,
            boxes: true,
            marked_row: marked.map_or(-1, |row| i32::try_from(row).unwrap_or(i32::MAX)),
            marked_text: marked
                .and_then(|row| lines.get(row))
                .map(|line| line.spoken_name.clone())
                .unwrap_or_default(),
            empty_text: match (is_empty, self.words.is_empty()) {
                (false, _) => String::new(),
                (true, true) => "Everybody is in this group already.".to_owned(),
                (true, false) => format!("No contact matches “{}”", self.words),
            },
            act_text: match u32::try_from(self.ticked.len()).unwrap_or(u32::MAX) {
                0 => String::new(),
                count => format!("Add {}", people(count)),
            },
            back_text: "Cancel",
        }
    }

    pub(crate) fn search(&mut self, text: &str) {
        let text = text.trim();
        if text != self.words {
            text.clone_into(&mut self.words);
            self.ask();
        }
    }

    pub(crate) fn move_mark(&mut self, step: i32) {
        let last = self.people.iter().flatten().count().saturating_sub(1);
        let step = isize::try_from(step).unwrap_or(0);
        self.marked = self.marked.saturating_add_signed(step).min(last);
    }

    /// The box of a row that is shown; below 0 it is Enter while none is marked.
    pub(crate) fn toggle(&mut self, row: i32) {
        if row < 0 {
            self.entered_early = self.is_asked;
            return;
        }
        let row = usize::try_from(row).ok();
        let Some((at, contact)) =
            row.and_then(|row| Some((row, self.people.as_ref()?.get(row)?.contact)))
        else {
            return;
        };
        self.marked = at;
        if self.ticked.contains(&contact) {
            self.ticked.retain(|one| *one != contact);
        } else {
            self.ticked.push(contact);
        }
    }

    pub(crate) fn act(&mut self) {
        let Some((group, _)) = self.group else {
            return;
        };
        if self.ticked.is_empty() {
            return;
        }
        let join = std::mem::take(&mut self.ticked);
        let deed = Deed::Members {
            group,
            join,
            leave: Vec::new(),
        };
        self.effects.push(Does::Send(ContactsCommand::Do(deed)));
        self.effects.push(Does::Finished);
        self.close();
    }
}
