//! The panel "Groups…" (DESIGN §3.38): which groups the chosen people are in, by a box beside each, and the step that makes a new one.
//! Plain Rust, tested without Qt.

use my_mail_core::AccountId;
use my_mail_core::contacts::{
    ContactId, ContactsCommand, ContactsEvent, Deed, Did, GroupChoice, NotDone,
};

use super::contacts_doing::Does;
use super::contacts_text::{marks, not_done, spoken};
use super::mail_data::MailData;

/// A row: an account's name, or a group.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Line {
    pub(crate) kind: &'static str,
    pub(crate) name: String,
    pub(crate) state: &'static str,
    pub(crate) note: &'static str,
    pub(crate) marks: String,
    pub(crate) spoken_name: String,
    /// The group's place among all of them.
    at: Option<usize>,
}

/// What the panel shows besides the rows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) page: &'static str,
    pub(crate) marked_row: i32,
    pub(crate) marked_text: String,
    pub(crate) empty_text: String,
    pub(crate) create_text: String,
    pub(crate) new_name: String,
    pub(crate) problem: String,
    pub(crate) create_action_text: &'static str,
}

/// The panel.
#[derive(Debug, Default)]
pub(crate) struct GroupsView {
    data: MailData,
    contacts: Vec<ContactId>,
    request: u64,
    /// `None` until the core has said it.
    groups: Option<Vec<GroupChoice>>,
    accounts: Vec<AccountId>,
    words: String,
    /// The marked group, by its place among all; `None` is the line that makes a new one.
    marked: Option<usize>,
    creates: bool,
    /// Enter was pressed before the core had said which groups there are.
    entered_early: bool,
    /// The name that was sent, until it is made.
    making: Option<String>,
    problem: String,
    effects: Vec<Does>,
}

impl GroupsView {
    pub(crate) fn take_effects(&mut self) -> Vec<Does> {
        std::mem::take(&mut self.effects)
    }

    pub(crate) fn set_data(&mut self, data: &MailData) {
        self.data.clone_from(data);
    }

    pub(crate) fn open(&mut self, contacts: Vec<ContactId>) {
        *self = Self {
            data: std::mem::take(&mut self.data),
            request: self.request,
            contacts,
            ..Self::default()
        };
        self.ask();
    }

    fn ask(&mut self) {
        self.request += 1;
        let (request, contacts) = (self.request, self.contacts.clone());
        self.effects
            .push(Does::Send(ContactsCommand::Groups { request, contacts }));
    }

    pub(crate) fn close(&mut self) {
        self.contacts.clear();
        self.groups = None;
        self.entered_early = false;
    }

    pub(crate) fn apply(&mut self, event: &ContactsEvent) {
        if self.contacts.is_empty() {
            return;
        }
        match event {
            ContactsEvent::Groups {
                request,
                groups,
                accounts,
            } if *request == self.request => {
                let marked = self
                    .marked
                    .and_then(|at| self.groups.as_ref()?.get(at))
                    .map(|choice| choice.group.id);
                let is_first = self.groups.is_none();
                self.groups = Some(groups.clone());
                self.accounts.clone_from(accounts);
                self.marked = groups
                    .iter()
                    .position(|choice| Some(choice.group.id) == marked);
                if is_first {
                    self.marked = self.found().first().copied();
                    if std::mem::take(&mut self.entered_early) {
                        self.enter_now();
                    }
                }
            }
            ContactsEvent::Did {
                what: Did::MadeGroup { name, .. },
                ..
            } if self.making.as_ref() == Some(name) => {
                self.effects.push(Does::Finished);
                self.close();
            }
            ContactsEvent::Did { .. } | ContactsEvent::Undone { .. } => self.ask(),
            ContactsEvent::NotDone(why) => {
                if self.making.take().is_some() {
                    not_done(*why)
                        .unwrap_or_default()
                        .clone_into(&mut self.problem);
                }
                // A box that was set at once is as it was.
                self.ask();
            }
            _ => {}
        }
    }

    // ----- What is shown -----

    /// The places of the groups whose names fit what was typed.
    fn found(&self) -> Vec<usize> {
        let groups = self.groups.iter().flatten().enumerate();
        let fits = |name: &str| self.words.is_empty() || !marks(name, &self.words).is_empty();
        groups
            .filter(|(_, choice)| fits(&choice.group.name))
            .map(|(at, _)| at)
            .collect()
    }

    pub(crate) fn lines(&self) -> Vec<Line> {
        let groups = self.groups.as_deref().unwrap_or_default();
        let mut lines = Vec::new();
        let mut account = None;
        for at in self.found() {
            let choice = &groups[at];
            let group = &choice.group;
            if account != Some(group.account) {
                account = Some(group.account);
                let name = self.data.name(group.account).to_owned();
                lines.push(Line {
                    kind: "account",
                    spoken_name: name.clone(),
                    name,
                    state: "off",
                    ..Line::default()
                });
            }
            let state = match choice.inside {
                0 => "off",
                inside if inside >= choice.of => "on",
                _ => "some",
            };
            // Only a box that is on takes people out.
            let is_last = choice.ends_when_empty && state == "on" && choice.inside >= group.people;
            let note = if is_last {
                "The group goes with the last person in it."
            } else {
                ""
            };
            let said = match state {
                "on" => "chosen",
                "some" => "chosen for some of them",
                _ => "not chosen",
            };
            lines.push(Line {
                kind: "group",
                name: group.name.clone(),
                state,
                note,
                marks: marks(&group.name, &self.words),
                spoken_name: spoken(&[&group.name, said, note]),
                at: Some(at),
            });
        }
        lines
    }

    pub(crate) fn face(&self) -> Face {
        let lines = self.lines();
        let row = match self.marked {
            Some(at) => lines.iter().position(|line| line.at == Some(at)),
            None => None,
        };
        let row = row.unwrap_or(lines.len());
        let has_groups = self
            .groups
            .as_ref()
            .is_some_and(|groups| !groups.is_empty());
        let empty_text = match &self.groups {
            Some(_) if has_groups && lines.is_empty() => {
                format!("No group matches “{}”", self.words)
            }
            Some(_) if !has_groups && self.accounts.is_empty() => {
                "This account has no groups.".to_owned()
            }
            _ => String::new(),
        };
        Face {
            page: if self.creates { "create" } else { "list" },
            marked_row: i32::try_from(row).unwrap_or(i32::MAX),
            marked_text: lines
                .get(row)
                .map_or_else(|| self.create_text(), |line| line.spoken_name.clone()),
            empty_text,
            create_text: self.create_text(),
            new_name: if self.creates {
                self.words.clone()
            } else {
                String::new()
            },
            problem: self.problem.clone(),
            create_action_text: "Create and add",
        }
    }

    /// The line after the list; empty where no group can be made.
    fn create_text(&self) -> String {
        if self.accounts.is_empty() {
            String::new()
        } else {
            "New group".to_owned()
        }
    }

    // ----- What the user does -----

    /// The Enter from before the groups were known. Nobody has seen them yet: a group is only joined whose whole name was typed, nobody is taken
    /// out of one, and of several that fit the first is marked, as if nothing had been pressed.
    fn enter_now(&mut self) {
        let found = self.found();
        if found.is_empty() {
            self.start_create();
            return;
        }
        let groups = self.groups.as_deref().unwrap_or_default();
        let is_named =
            |at: &usize| groups[*at].group.name.to_lowercase() == self.words.to_lowercase();
        let named: Vec<usize> = found.into_iter().filter(is_named).collect();
        let [at] = named[..] else {
            return;
        };
        self.marked = Some(at);
        let is_outside = groups[at].inside < groups[at].of;
        let row = self.lines().iter().position(|line| line.at == Some(at));
        if let Some(row) = row.and_then(|row| i32::try_from(row).ok())
            && is_outside
        {
            self.toggle(row);
        }
    }

    pub(crate) fn search(&mut self, text: &str) {
        self.entered_early = false;
        text.trim().clone_into(&mut self.words);
        self.marked = self.found().first().copied();
    }

    pub(crate) fn move_mark(&mut self, step: i32) {
        self.entered_early = false;
        let found = self.found();
        // The line that makes a new one is the last stop.
        let last = if self.accounts.is_empty() {
            found.len().saturating_sub(1)
        } else {
            found.len()
        };
        let at = self
            .marked
            .and_then(|marked| found.iter().position(|at| *at == marked))
            .unwrap_or(found.len());
        let step = isize::try_from(step).unwrap_or(0);
        self.marked = found.get(at.saturating_add_signed(step).min(last)).copied();
    }

    pub(crate) fn toggle(&mut self, row: i32) {
        let lines = self.lines();
        let line = usize::try_from(row).ok().and_then(|row| lines.get(row));
        let Some(at) = line.and_then(|line| line.at) else {
            return;
        };
        self.marked = Some(at);
        let contacts = self.contacts.clone();
        let Some(choice) = self.groups.as_mut().and_then(|groups| groups.get_mut(at)) else {
            return;
        };
        let group = choice.group.id;
        let (join, leave) = if choice.inside >= choice.of {
            choice.group.people = choice.group.people.saturating_sub(choice.inside);
            choice.inside = 0;
            (Vec::new(), contacts)
        } else {
            choice.group.people += choice.of - choice.inside;
            choice.inside = choice.of;
            (contacts, Vec::new())
        };
        let deed = Deed::Members { group, join, leave };
        self.effects.push(Does::Send(ContactsCommand::Do(deed)));
    }

    pub(crate) fn start_create(&mut self) {
        if self.groups.is_none() {
            self.entered_early = true;
            return;
        }
        self.creates = !self.accounts.is_empty();
        self.problem.clear();
    }

    pub(crate) fn back(&mut self) {
        self.creates = false;
        self.making = None;
        self.problem.clear();
    }

    /// Makes a group of that name in the account of the marked one, and puts them in.
    pub(crate) fn create(&mut self, name: &str) {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        let groups = self.groups.as_deref().unwrap_or_default();
        let marked = self
            .marked
            .and_then(|at| groups.get(at))
            .map(|choice| choice.group.account);
        let account = marked
            .filter(|account| self.accounts.contains(account))
            .or(self.accounts.first().copied());
        let Some(account) = account else {
            return;
        };
        let taken = groups.iter().map(|choice| &choice.group);
        let mut taken = taken.filter(|group| {
            group.account == account && group.name.to_lowercase() == name.to_lowercase()
        });
        self.problem = if name.is_empty() {
            not_done(NotDone::NoName).unwrap_or_default().to_owned()
        } else if let Some(group) = taken.next() {
            format!("There is already a group called {} here.", group.name)
        } else {
            String::new()
        };
        if self.problem.is_empty() && self.making.is_none() {
            self.making = Some(name.clone());
            let contacts = self.contacts.clone();
            let deed = Deed::MakeGroup {
                account,
                name,
                contacts,
            };
            self.effects.push(Does::Send(ContactsCommand::Do(deed)));
        }
    }
}
